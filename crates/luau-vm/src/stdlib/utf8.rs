use crate::VResult;
use crate::api::*;
use crate::state::State;

const MAXUNICODE: u32 = 0x10FFFF;

fn iscont(s: &[u8], i: usize) -> bool {
    s.get(i).is_some_and(|&c| c & 0xC0 == 0x80)
}

fn u_posrelat(pos: i32, len: usize) -> i32 {
    if pos >= 0 {
        pos
    } else if (0usize.wrapping_sub(pos as isize as usize)) > len {
        0
    } else {
        len as i32 + pos + 1
    }
}

fn decode(s: &[u8], i: usize) -> Option<(u32, usize)> {
    const LIMITS: [u32; 4] = [0xFF, 0x7F, 0x7FF, 0xFFFF];
    let byte = |k: usize| s.get(k).copied().unwrap_or(0) as u32;
    let mut c = byte(i);
    let mut res: u32 = 0;
    let mut count = 0usize;
    if c < 0x80 {
        res = c;
    } else {
        while c & 0x40 != 0 {
            count += 1;
            let cc = byte(i + count);
            if cc & 0xC0 != 0x80 {
                return None;
            }
            res = (res << 6) | (cc & 0x3F);
            c <<= 1;
        }
        res |= (c & 0x7F) << (count * 5);
        if count > 3 || res > MAXUNICODE || res <= LIMITS[count] {
            return None;
        }
        if res.wrapping_sub(0xD800) < 0x800 {
            return None;
        }
    }
    Some((res, i + count + 1))
}

unsafe fn utflen(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len();
        let mut posi = u_posrelat(optinteger(l, 2, 1)?, len);
        let mut posj = u_posrelat(optinteger(l, 3, -1)?, len);
        posi -= 1;
        if !(0 <= posi && posi <= len as i32) {
            return Err(argerror(l, 2, "initial position out of string"));
        }
        posj -= 1;
        if posj >= len as i32 {
            return Err(argerror(l, 3, "final position out of string"));
        }
        let mut n = 0;
        while posi <= posj {
            match decode(s, posi as usize) {
                None => {
                    pushnil(l);
                    pushinteger(l, posi + 1);
                    return Ok(2);
                }
                Some((_, next)) => posi = next as i32,
            }
            n += 1;
        }
        pushinteger(l, n);
        Ok(1)
    }
}

unsafe fn codepoint(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len();
        let posi = u_posrelat(optinteger(l, 2, 1)?, len);
        let pose = u_posrelat(optinteger(l, 3, posi)?, len);
        if posi < 1 {
            return Err(argerror(l, 2, "out of range"));
        }
        if pose > len as i32 {
            return Err(argerror(l, 3, "out of range"));
        }
        if posi > pose {
            return Ok(0);
        }
        checkstack_msg(l, pose - posi + 1, "string slice too long")?;
        let mut n = 0;
        let mut i = (posi - 1) as usize;
        while i < pose as usize {
            match decode(s, i) {
                None => return Err(error_msg(l, "invalid UTF-8 code")),
                Some((code, next)) => {
                    pushinteger(l, code as i32);
                    i = next;
                }
            }
            n += 1;
        }
        Ok(n)
    }
}

fn utf8esc(mut x: u32, out: &mut Vec<u8>) {
    let mut buff = [0u8; 8];
    let mut n = 1;
    if x < 0x80 {
        buff[7] = x as u8;
    } else {
        let mut mfb: u32 = 0x3f;
        loop {
            buff[8 - n] = (0x80 | (x & 0x3f)) as u8;
            n += 1;
            x >>= 6;
            mfb >>= 1;
            if x <= mfb {
                break;
            }
        }
        buff[8 - n] = ((!mfb << 1) | x) as u8;
    }
    out.extend_from_slice(&buff[8 - n..]);
}

unsafe fn utfchar(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut out = Vec::new();
        for i in 1..=n {
            let code = checkinteger(l, i)?;
            if !(0 <= code && code as u32 <= MAXUNICODE) {
                return Err(argerror(l, i, "value out of range"));
            }
            utf8esc(code as u32, &mut out);
        }
        pushlstring(l, &out)?;
        Ok(1)
    }
}

unsafe fn byteoffset(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len();
        let mut n = checkinteger(l, 2)?;
        let def = if n >= 0 { 1 } else { len as i32 + 1 };
        let mut posi = u_posrelat(optinteger(l, 3, def)?, len);
        posi -= 1;
        if !(0 <= posi && posi <= len as i32) {
            return Err(argerror(l, 3, "position out of range"));
        }
        if n == 0 {
            while posi > 0 && iscont(s, posi as usize) {
                posi -= 1;
            }
        } else {
            if iscont(s, posi as usize) {
                return Err(error_msg(l, "initial position is a continuation byte"));
            }
            if n < 0 {
                while n < 0 && posi > 0 {
                    loop {
                        posi -= 1;
                        if !(posi > 0 && iscont(s, posi as usize)) {
                            break;
                        }
                    }
                    n += 1;
                }
            } else {
                n -= 1;
                while n > 0 && posi < len as i32 {
                    loop {
                        posi += 1;
                        if !iscont(s, posi as usize) {
                            break;
                        }
                    }
                    n -= 1;
                }
            }
        }
        if n == 0 {
            pushinteger(l, posi + 1);
        } else {
            pushnil(l);
        }
        Ok(1)
    }
}

unsafe fn iter_aux(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len() as i32;
        let mut n = tonumber(l, 2) as i32 - 1;
        if n < 0 {
            n = 0;
        } else if n < len {
            n += 1;
            while iscont(s, n as usize) {
                n += 1;
            }
        }
        if n >= len {
            return Ok(0);
        }
        match decode(s, n as usize) {
            Some((code, next)) if !iscont(s, next) => {
                pushinteger(l, n + 1);
                pushinteger(l, code as i32);
                Ok(2)
            }
            _ => Err(error_msg(l, "invalid UTF-8 code")),
        }
    }
}

unsafe fn iter_codes(l: *mut State) -> VResult<i32> {
    unsafe {
        checklstring(l, 1)?;
        pushcfunction(l, iter_aux, "")?;
        pushvalue(l, 1);
        pushinteger(l, 0);
        Ok(3)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "utf8",
            &[
                ("offset", byteoffset),
                ("codepoint", codepoint),
                ("char", utfchar),
                ("len", utflen),
                ("codes", iter_codes),
            ],
        )?;
        pushlstring(l, b"[\0-\x7F\xC2-\xF4][\x80-\xBF]*")?;
        setfield(l, -2, "charpattern")?;
        pop(l, 1);
        Ok(())
    }
}
