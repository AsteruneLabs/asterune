use crate::VResult;
use crate::api::*;
use crate::state::State;

fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

unsafe fn create(l: *mut State) -> VResult<i32> {
    unsafe {
        let count = gettop(l);
        let x = checknumber(l, 1)?;
        let y = checknumber(l, 2)?;
        let z = if count >= 3 { checknumber(l, 3)? } else { 0.0 };
        pushvector(l, x as f32, y as f32, z as f32);
        Ok(1)
    }
}

unsafe fn magnitude(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkvector(l, 1)?;
        pushnumber(l, (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() as f64);
        Ok(1)
    }
}

unsafe fn normalize(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkvector(l, 1)?;
        let inv = 1.0 / (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        pushvector(l, v[0] * inv, v[1] * inv, v[2] * inv);
        Ok(1)
    }
}

unsafe fn cross(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checkvector(l, 1)?;
        let b = checkvector(l, 2)?;
        pushvector(
            l,
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        );
        Ok(1)
    }
}

unsafe fn dot(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checkvector(l, 1)?;
        let b = checkvector(l, 2)?;
        pushnumber(l, (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) as f64);
        Ok(1)
    }
}

unsafe fn angle(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checkvector(l, 1)?;
        let b = checkvector(l, 2)?;
        let axis = if type_(l, 3) <= 0 {
            None
        } else {
            Some(checkvector(l, 3)?)
        };
        let c = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let sin_a = ((c[0] * c[0] + c[1] * c[1] + c[2] * c[2]) as f64).sqrt();
        let cos_a = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) as f64;
        let mut angle = sin_a.atan2(cos_a);
        if let Some(axis) = axis
            && c[0] * axis[0] + c[1] * axis[1] + c[2] * axis[2] < 0.0
        {
            angle = -angle;
        }
        pushnumber(l, angle);
        Ok(1)
    }
}

macro_rules! map1 {
    ($name:ident, $f:expr) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let v = checkvector(l, 1)?;
                let f: fn(f32) -> f32 = $f;
                pushvector(l, f(v[0]), f(v[1]), f(v[2]));
                Ok(1)
            }
        }
    };
}

map1!(floor, f32::floor);
map1!(ceil, f32::ceil);
map1!(abs, f32::abs);
map1!(sign_fn, sign);

unsafe fn clamp(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkvector(l, 1)?;
        let min = checkvector(l, 2)?;
        let max = checkvector(l, 3)?;
        for (i, axis) in ["x", "y", "z"].iter().enumerate() {
            if !(min[i] <= max[i]) {
                return Err(argerror(
                    l,
                    3,
                    &format!("max.{axis} must be greater than or equal to min.{axis}"),
                ));
            }
        }
        let c = |v: f32, lo: f32, hi: f32| {
            let r = if v < lo { lo } else { v };
            if r > hi { hi } else { r }
        };
        pushvector(
            l,
            c(v[0], min[0], max[0]),
            c(v[1], min[1], max[1]),
            c(v[2], min[2], max[2]),
        );
        Ok(1)
    }
}

unsafe fn minmax(l: *mut State, max: bool) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut r = checkvector(l, 1)?;
        for i in 2..=n {
            let b = checkvector(l, i)?;
            for k in 0..3 {
                if (max && b[k] > r[k]) || (!max && b[k] < r[k]) {
                    r[k] = b[k];
                }
            }
        }
        pushvector(l, r[0], r[1], r[2]);
        Ok(1)
    }
}

unsafe fn vmin(l: *mut State) -> VResult<i32> {
    unsafe { minmax(l, false) }
}
unsafe fn vmax(l: *mut State) -> VResult<i32> {
    unsafe { minmax(l, true) }
}

unsafe fn lerp(l: *mut State) -> VResult<i32> {
    unsafe {
        let a = checkvector(l, 1)?;
        let b = checkvector(l, 2)?;
        let t = checknumber(l, 3)? as f32;
        let f = |a: f32, b: f32| if t == 1.0 { b } else { a + (b - a) * t };
        pushvector(l, f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]));
        Ok(1)
    }
}

unsafe fn index(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkvector(l, 1)?;
        let name = checklstring(l, 2)?;
        if name.len() == 1 {
            let ic = (name[0] | b' ').wrapping_sub(b'x');
            if ic < 3 {
                pushnumber(l, v[ic as usize] as f64);
                return Ok(1);
            }
        }
        let name = String::from_utf8_lossy(name).into_owned();
        Err(error_msg(
            l,
            &format!("attempt to index vector with '{name}'"),
        ))
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "vector",
            &[
                ("create", create),
                ("magnitude", magnitude),
                ("normalize", normalize),
                ("cross", cross),
                ("dot", dot),
                ("angle", angle),
                ("floor", floor),
                ("ceil", ceil),
                ("abs", abs),
                ("sign", sign_fn),
                ("clamp", clamp),
                ("max", vmax),
                ("min", vmin),
                ("lerp", lerp),
            ],
        )?;
        pushvector(l, 0.0, 0.0, 0.0);
        setfield(l, -2, "zero")?;
        pushvector(l, 1.0, 1.0, 1.0);
        setfield(l, -2, "one")?;
        createtable(l, 0, 1)?;
        pushvector(l, 0.0, 0.0, 0.0);
        pushvalue(l, -2);
        setmetatable(l, -2)?;
        pop(l, 1);
        pushcfunction(l, index, "")?;
        setfield(l, -2, "__index")?;
        setreadonly(l, -1, true)?;
        pop(l, 2);
        Ok(())
    }
}
