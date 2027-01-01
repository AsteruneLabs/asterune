use crate::VResult;
use crate::api::*;
use crate::state::State;

const NBITS: i32 = 32;

unsafe fn andaux(l: *mut State) -> VResult<u32> {
    unsafe {
        let n = gettop(l);
        let mut r: u32 = !0;
        for i in 1..=n {
            r &= checkunsigned(l, i)?;
        }
        Ok(r)
    }
}

unsafe fn band(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = andaux(l)?;
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn btest(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = andaux(l)?;
        pushboolean(l, r != 0);
        Ok(1)
    }
}

unsafe fn bor(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut r: u32 = 0;
        for i in 1..=n {
            r |= checkunsigned(l, i)?;
        }
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn bxor(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut r: u32 = 0;
        for i in 1..=n {
            r ^= checkunsigned(l, i)?;
        }
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn bnot(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = !checkunsigned(l, 1)?;
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn shift(l: *mut State, r: u32, i: i32) -> VResult<i32> {
    unsafe {
        let r = if i < 0 {
            let i = -i;
            if i >= NBITS { 0 } else { r >> i }
        } else if i >= NBITS {
            0
        } else {
            r << i
        };
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn lshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let i = checkinteger(l, 2)?;
        shift(l, r, i)
    }
}

unsafe fn rshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let i = checkinteger(l, 2)?;
        shift(l, r, i.wrapping_neg())
    }
}

unsafe fn arshift(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let i = checkinteger(l, 2)?;
        if i < 0 || r & (1u32 << (NBITS - 1)) == 0 {
            return shift(l, r, i.wrapping_neg());
        }
        let r = if i >= NBITS {
            !0u32
        } else {
            (r >> i) | !(!0u32 >> i)
        };
        pushunsigned(l, r);
        Ok(1)
    }
}

unsafe fn rotate(l: *mut State, i: i32) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let i = (i & (NBITS - 1)) as u32;
        pushunsigned(l, r.rotate_left(i));
        Ok(1)
    }
}

unsafe fn lrotate(l: *mut State) -> VResult<i32> {
    unsafe {
        let i = checkinteger(l, 2)?;
        rotate(l, i)
    }
}

unsafe fn rrotate(l: *mut State) -> VResult<i32> {
    unsafe {
        let i = checkinteger(l, 2)?;
        rotate(l, i.wrapping_neg())
    }
}

unsafe fn fieldargs(l: *mut State, farg: i32) -> VResult<(i32, i32)> {
    unsafe {
        let f = checkinteger(l, farg)?;
        let w = optinteger(l, farg + 1, 1)?;
        if f < 0 {
            return Err(argerror(l, farg, "field cannot be negative"));
        }
        if w <= 0 {
            return Err(argerror(l, farg + 1, "width must be positive"));
        }
        if f + w > NBITS {
            return Err(error_msg(l, "trying to access non-existent bits"));
        }
        Ok((f, w))
    }
}

fn mask(w: i32) -> u32 {
    !((!0u32).wrapping_shl(w as u32 - 1) << 1)
}

unsafe fn extract(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let (f, w) = fieldargs(l, 2)?;
        pushunsigned(l, (r >> f) & mask(w));
        Ok(1)
    }
}

unsafe fn breplace(l: *mut State) -> VResult<i32> {
    unsafe {
        let r = checkunsigned(l, 1)?;
        let v = checkunsigned(l, 2)?;
        let (f, w) = fieldargs(l, 3)?;
        let m = mask(w);
        let v = v & m;
        pushunsigned(l, (r & !(m << f)) | (v << f));
        Ok(1)
    }
}

unsafe fn countlz(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkunsigned(l, 1)?;
        pushinteger(l, v.leading_zeros() as i32);
        Ok(1)
    }
}

unsafe fn countrz(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkunsigned(l, 1)?;
        pushinteger(l, v.trailing_zeros() as i32);
        Ok(1)
    }
}

unsafe fn byteswap(l: *mut State) -> VResult<i32> {
    unsafe {
        let v = checkunsigned(l, 1)?;
        pushunsigned(l, v.swap_bytes());
        Ok(1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "bit32",
            &[
                ("arshift", arshift),
                ("band", band),
                ("bnot", bnot),
                ("bor", bor),
                ("bxor", bxor),
                ("btest", btest),
                ("extract", extract),
                ("lrotate", lrotate),
                ("lshift", lshift),
                ("replace", breplace),
                ("rrotate", rrotate),
                ("rshift", rshift),
                ("countlz", countlz),
                ("countrz", countrz),
                ("byteswap", byteswap),
            ],
        )?;
        pop(l, 1);
        Ok(())
    }
}
