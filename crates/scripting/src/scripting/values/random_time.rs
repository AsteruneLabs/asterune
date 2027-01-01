use glam::{Vec2, Vec3};
use mlua::{
    FromLua, Function, Lua, MetaMethod, UserData, UserDataFields, UserDataMethods, Value, Variadic,
};

use crate::scripting::context::Ctx;
use crate::scripting::host::helpers::value_as_f32;
use crate::scripting::values::dimensions::LuaVec2;
use crate::scripting::values::spatial::LuaVec3;
use crate::shared_state::SharedCell;

#[derive(Clone)]
pub(crate) struct LuaRandom {
    state: SharedCell<[u64; 4]>,
}

impl LuaRandom {
    fn from_seed(seed: i64) -> Self {
        let mut z = seed as u64;
        let mut next = || {
            z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = z;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        };
        Self {
            state: SharedCell::new([next(), next(), next(), next()]),
        }
    }

    fn next_u64(&self) -> u64 {
        let mut s = self.state.get();
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        self.state.set(s);
        result
    }

    fn next_unit(&self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn next_integer(&self, min: i64, max: i64) -> i64 {
        if min >= max {
            return min;
        }
        let span = (max as i128 - min as i128 + 1) as u128;
        let limit = u128::from(u64::MAX) + 1;
        let zone = limit - (limit % span);
        loop {
            let draw = u128::from(self.next_u64());
            if draw < zone {
                return (min as i128 + (draw % span) as i128) as i64;
            }
        }
    }
}

impl mlua::FromLua for LuaRandom {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(value.borrow::<LuaRandom>()?.clone()),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Random".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRandom {
    fn add_fields<F: mlua::UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Random");
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("NextNumber", |_, this, range: Variadic<f64>| {
            Ok(match range.len() {
                0 => this.next_unit(),
                _ => {
                    let min = range.first().copied().unwrap_or(0.0);
                    let max = range.get(1).copied().unwrap_or(1.0);
                    min + this.next_unit() * (max - min)
                }
            })
        });
        methods.add_method("NextInteger", |_, this, (min, max): (i64, i64)| {
            Ok(this.next_integer(min, max))
        });
        methods.add_method("NextUnitVector", |_, this, ()| {
            loop {
                let point = Vec3::new(
                    (this.next_unit() * 2.0 - 1.0) as f32,
                    (this.next_unit() * 2.0 - 1.0) as f32,
                    (this.next_unit() * 2.0 - 1.0) as f32,
                );
                let length = point.length();
                if (0.001..=1.0).contains(&length) {
                    return Ok(LuaVec3(point / length));
                }
            }
        });
        methods.add_method("Shuffle", |_, this, table: mlua::Table| {
            let length = table.raw_len();
            for index in (2..=length).rev() {
                let other = this.next_integer(1, index as i64) as usize;
                let a: Value = table.raw_get(index)?;
                let b: Value = table.raw_get(other)?;
                table.raw_set(index, b)?;
                table.raw_set(other, a)?;
            }
            Ok(())
        });
        methods.add_method("Clone", |_, this, ()| {
            Ok(LuaRandom {
                state: SharedCell::new(this.state.get()),
            })
        });
        methods.add_meta_method(MetaMethod::ToString, |_, _, ()| Ok("Random"));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaDateTime {
    unix_millis: i64,
}

impl mlua::FromLua for LuaDateTime {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaDateTime>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "DateTime".to_owned(),
                message: None,
            }),
        }
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = (z - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u64;
    let mp = if month > 2 { month - 3 } else { month + 9 } as u64;
    let day_of_year = (153 * mp + 2) / 5 + u64::from(day) - 1;
    let day_of_era = 365 * year_of_era + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era as i64 - 719_468
}

impl LuaDateTime {
    fn parts(self) -> (i64, u32, u32, u32, u32, u32, u32) {
        let millis = self.unix_millis;
        let seconds = millis.div_euclid(1000);
        let millisecond = millis.rem_euclid(1000) as u32;
        let days = seconds.div_euclid(86_400);
        let day_seconds = seconds.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        (
            year,
            month,
            day,
            (day_seconds / 3600) as u32,
            (day_seconds % 3600 / 60) as u32,
            (day_seconds % 60) as u32,
            millisecond,
        )
    }

    fn from_parts(
        year: i64,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        millisecond: u32,
    ) -> Self {
        let days = days_from_civil(year, month.clamp(1, 12), day.clamp(1, 31));
        let seconds =
            days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
        Self {
            unix_millis: seconds * 1000 + i64::from(millisecond),
        }
    }

    fn iso8601(self) -> String {
        let (year, month, day, hour, minute, second, millis) = self.parts();
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
    }

    fn parse_iso8601(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() < 19 {
            return None;
        }
        let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
        let year = number(0..4)?;
        let month = number(5..7)? as u32;
        let day = number(8..10)? as u32;
        let hour = number(11..13)? as u32;
        let minute = number(14..16)? as u32;
        let second = number(17..19)? as u32;
        let millis = text
            .get(19..)
            .and_then(|rest| rest.strip_prefix('.'))
            .map(|rest| {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                let mut padded = digits;
                padded.truncate(3);
                while padded.len() < 3 {
                    padded.push('0');
                }
                padded.parse::<u32>().unwrap_or(0)
            })
            .unwrap_or(0);
        Some(Self::from_parts(
            year, month, day, hour, minute, second, millis,
        ))
    }
}

impl UserData for LuaDateTime {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "DateTime");
        fields.add_field_method_get("UnixTimestamp", |_, this| {
            Ok(this.unix_millis.div_euclid(1000))
        });
        fields.add_field_method_get("UnixTimestampMillis", |_, this| Ok(this.unix_millis));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        for name in ["ToUniversalTime", "ToLocalTime"] {
            methods.add_method(name, move |lua, this, ()| {
                let (year, month, day, hour, minute, second, millisecond) = this.parts();
                let table = lua.create_table()?;
                table.set("Year", year)?;
                table.set("Month", month)?;
                table.set("Day", day)?;
                table.set("Hour", hour)?;
                table.set("Minute", minute)?;
                table.set("Second", second)?;
                table.set("Millisecond", millisecond)?;
                Ok(table)
            });
        }
        for name in ["ToIsoDate", "ToUniversalIsoDate"] {
            methods.add_method(name, move |_, this, ()| Ok(this.iso8601()));
        }
        methods.add_method("Format", |_, this, pattern: String| {
            let (year, month, day, hour, minute, second, millis) = this.parts();
            let mut out = String::new();
            let mut chars = pattern.chars().peekable();
            while let Some(ch) = chars.next() {
                if ch != '%' {
                    out.push(ch);
                    continue;
                }
                match chars.next() {
                    Some('Y') => out.push_str(&format!("{year:04}")),
                    Some('m') => out.push_str(&format!("{month:02}")),
                    Some('d') => out.push_str(&format!("{day:02}")),
                    Some('H') => out.push_str(&format!("{hour:02}")),
                    Some('M') => out.push_str(&format!("{minute:02}")),
                    Some('S') => out.push_str(&format!("{second:02}")),
                    Some('L') => out.push_str(&format!("{millis:03}")),
                    Some('%') => out.push('%'),
                    Some(other) => {
                        out.push('%');
                        out.push(other);
                    }
                    None => out.push('%'),
                }
            }
            Ok(out)
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaDateTime| {
            Ok(this.unix_millis == other.unix_millis)
        });
        methods.add_meta_method(MetaMethod::Lt, |_, this, other: LuaDateTime| {
            Ok(this.unix_millis < other.unix_millis)
        });
        methods.add_meta_method(MetaMethod::Le, |_, this, other: LuaDateTime| {
            Ok(this.unix_millis <= other.unix_millis)
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(this.iso8601()));
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaRect {
    min: Vec2,
    max: Vec2,
}

impl LuaRect {
    pub(crate) fn from_array(value: [f32; 4]) -> Self {
        Self {
            min: Vec2::new(value[0], value[1]),
            max: Vec2::new(value[2], value[3]),
        }
    }

    pub(crate) fn to_array(self) -> [f32; 4] {
        [self.min.x, self.min.y, self.max.x, self.max.y]
    }
}

impl mlua::FromLua for LuaRect {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaRect>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Rect".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaRect {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Rect");
        fields.add_field_method_get("Min", |_, this| Ok(LuaVec2(this.min)));
        fields.add_field_method_get("Max", |_, this| Ok(LuaVec2(this.max)));
        fields.add_field_method_get("Width", |_, this| Ok(this.max.x - this.min.x));
        fields.add_field_method_get("Height", |_, this| Ok(this.max.y - this.min.y));
        fields.add_field_method_get("Size", |_, this| Ok(LuaVec2(this.max - this.min)));
        fields.add_field_method_get("Center", |_, this| Ok(LuaVec2((this.min + this.max) * 0.5)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: LuaRect| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "{}, {}, {}, {}",
                this.min.x, this.min.y, this.max.x, this.max.y
            ))
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LuaVec2int16 {
    x: i16,
    y: i16,
}

impl mlua::FromLua for LuaVec2int16 {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(value) => Ok(*value.borrow::<LuaVec2int16>()?),
            other => Err(mlua::Error::FromLuaConversionError {
                from: other.type_name(),
                to: "Vector2int16".to_owned(),
                message: None,
            }),
        }
    }
}

impl UserData for LuaVec2int16 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_meta_field("__type", "Vector2int16");
        fields.add_field_method_get("X", |_, this| Ok(i64::from(this.x)));
        fields.add_field_method_get("Y", |_, this| Ok(i64::from(this.y)));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Add, |_, this, other: Self| {
            Ok(Self {
                x: this.x.wrapping_add(other.x),
                y: this.y.wrapping_add(other.y),
            })
        });
        methods.add_meta_method(MetaMethod::Sub, |_, this, other: Self| {
            Ok(Self {
                x: this.x.wrapping_sub(other.x),
                y: this.y.wrapping_sub(other.y),
            })
        });
        methods.add_meta_method(MetaMethod::Mul, |_, this, other: Value| {
            let (x, y) = match other {
                Value::UserData(ref data) => {
                    let other = data.borrow::<Self>()?;
                    (this.x.wrapping_mul(other.x), this.y.wrapping_mul(other.y))
                }
                scalar => {
                    let scalar = value_as_f32(&scalar).ok_or_else(|| {
                        mlua::Error::runtime("Vector2int16 * expects a number or a Vector2int16")
                    })?;
                    (
                        (f32::from(this.x) * scalar) as i16,
                        (f32::from(this.y) * scalar) as i16,
                    )
                }
            };
            Ok(Self { x, y })
        });
        methods.add_meta_method(MetaMethod::Unm, |_, this, ()| {
            Ok(Self {
                x: this.x.wrapping_neg(),
                y: this.y.wrapping_neg(),
            })
        });
        methods.add_meta_method(MetaMethod::Eq, |_, this, other: Self| Ok(*this == other));
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("{}, {}", this.x, this.y))
        });
    }
}

pub(crate) fn install_random_and_time_types(
    lua: &Lua,
    globals: &mlua::Table,
    ctx: &Ctx,
) -> mlua::Result<()> {
    if let Ok(os) = globals.get::<mlua::Table>("os")
        && let Ok(builtin) = os.get::<mlua::Function>("time")
    {
        let time_ctx = ctx.clone();
        os.set(
            "time",
            lua.create_function(move |_, date: mlua::Value| match date {
                mlua::Value::Nil => Ok(mlua::Value::Number(
                    time_ctx.world.borrow().unix_time().floor(),
                )),
                date => builtin.call::<mlua::Value>(date),
            })?,
        )?;
    }
    let random = lua.create_table()?;
    let seed_ctx = ctx.clone();
    random.set(
        "new",
        lua.create_function(move |_, seed: Option<i64>| {
            let seed = seed.unwrap_or_else(|| seed_ctx.world.borrow().fresh_seed() as i64);
            Ok(LuaRandom::from_seed(seed))
        })?,
    )?;
    globals.set("Random", random)?;

    let date_time = lua.create_table()?;
    let clock_ctx = ctx.clone();
    date_time.set(
        "now",
        lua.create_function(move |_, ()| {
            let millis = (clock_ctx.world.borrow().unix_time() * 1000.0) as i64;
            Ok(LuaDateTime {
                unix_millis: millis,
            })
        })?,
    )?;
    date_time.set(
        "fromUnixTimestamp",
        lua.create_function(|_, seconds: i64| {
            Ok(LuaDateTime {
                unix_millis: seconds.saturating_mul(1000),
            })
        })?,
    )?;
    date_time.set(
        "fromUnixTimestampMillis",
        lua.create_function(|_, millis: i64| {
            Ok(LuaDateTime {
                unix_millis: millis,
            })
        })?,
    )?;
    date_time.set(
        "fromUniversalTime",
        lua.create_function(
            |_,
             (year, month, day, hour, minute, second, millisecond): (
                Option<i64>,
                Option<u32>,
                Option<u32>,
                Option<u32>,
                Option<u32>,
                Option<u32>,
                Option<u32>,
            )| {
                Ok(LuaDateTime::from_parts(
                    year.unwrap_or(1970),
                    month.unwrap_or(1),
                    day.unwrap_or(1),
                    hour.unwrap_or(0),
                    minute.unwrap_or(0),
                    second.unwrap_or(0),
                    millisecond.unwrap_or(0),
                ))
            },
        )?,
    )?;
    date_time.set(
        "fromLocalTime",
        date_time.get::<Function>("fromUniversalTime")?,
    )?;
    date_time.set(
        "fromIsoDate",
        lua.create_function(|_, text: String| {
            LuaDateTime::parse_iso8601(&text).ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "DateTime.fromIsoDate: '{text}' is not an ISO 8601 date-time"
                ))
            })
        })?,
    )?;
    globals.set("DateTime", date_time)?;

    let rect = lua.create_table()?;
    rect.set(
        "new",
        lua.create_function(|lua, args: Variadic<Value>| {
            let (min, max) = if args.len() >= 4 {
                (
                    Vec2::new(
                        value_as_f32(&args[0]).unwrap_or(0.0),
                        value_as_f32(&args[1]).unwrap_or(0.0),
                    ),
                    Vec2::new(
                        value_as_f32(&args[2]).unwrap_or(0.0),
                        value_as_f32(&args[3]).unwrap_or(0.0),
                    ),
                )
            } else {
                let min = args
                    .first()
                    .cloned()
                    .map(|value| LuaVec2::from_lua(value, lua))
                    .transpose()?
                    .map(|value| value.0)
                    .unwrap_or(Vec2::ZERO);
                let max = args
                    .get(1)
                    .cloned()
                    .map(|value| LuaVec2::from_lua(value, lua))
                    .transpose()?
                    .map(|value| value.0)
                    .unwrap_or(Vec2::ZERO);
                (min, max)
            };
            Ok(LuaRect {
                min: min.min(max),
                max: min.max(max),
            })
        })?,
    )?;
    globals.set("Rect", rect)?;

    let vector2int16 = lua.create_table()?;
    vector2int16.set(
        "new",
        lua.create_function(|_, (x, y): (Option<f64>, Option<f64>)| {
            let clamp = |value: f64| value.clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16;
            Ok(LuaVec2int16 {
                x: clamp(x.unwrap_or(0.0)),
                y: clamp(y.unwrap_or(0.0)),
            })
        })?,
    )?;
    globals.set("Vector2int16", vector2int16)?;
    Ok(())
}
