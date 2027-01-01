use crate::VResult;
use crate::api::*;
use crate::state::State;
use crate::value::*;

pub const MAX_BUFFER_SIZE: usize = 1 << 30;

#[inline]
fn isoutofbounds(offset: i32, len: usize, size: u32) -> bool {
    (offset as u32 as u64) + size as u64 > len as u64
}

unsafe fn oob(l: *mut State) -> crate::Status {
    unsafe { error_msg(l, "buffer access out of bounds") }
}

unsafe fn create(l: *mut State) -> VResult<i32> {
    unsafe {
        let size = checkinteger(l, 1)?;
        if size < 0 {
            return Err(argerror(l, 1, "size"));
        }
        newbuffer(l, size as usize)?;
        Ok(1)
    }
}

unsafe fn fromstring(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?.to_vec();
        let data = newbuffer(l, s.len())?;
        std::ptr::copy_nonoverlapping(s.as_ptr(), data, s.len());
        Ok(1)
    }
}

unsafe fn tostring(l: *mut State) -> VResult<i32> {
    unsafe {
        let (data, len) = checkbuffer(l, 1)?;
        let bytes = std::slice::from_raw_parts(data, len).to_vec();
        pushlstring(l, &bytes)?;
        Ok(1)
    }
}

macro_rules! read_fn {
    ($name:ident, $t:ty) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let (buf, len) = checkbuffer(l, 1)?;
                let offset = checkinteger(l, 2)?;
                if isoutofbounds(offset, len, size_of::<$t>() as u32) {
                    return Err(oob(l));
                }
                let v = std::ptr::read_unaligned(buf.add(offset as usize) as *const $t);
                pushnumber(l, v as f64);
                Ok(1)
            }
        }
    };
}

macro_rules! write_int_fn {
    ($name:ident, $t:ty) => {
        unsafe fn $name(l: *mut State) -> VResult<i32> {
            unsafe {
                let (buf, len) = checkbuffer(l, 1)?;
                let offset = checkinteger(l, 2)?;
                let value = checkunsigned(l, 3)? as i32;
                if isoutofbounds(offset, len, size_of::<$t>() as u32) {
                    return Err(oob(l));
                }
                std::ptr::write_unaligned(buf.add(offset as usize) as *mut $t, value as $t);
                Ok(0)
            }
        }
    };
}

read_fn!(readi8, i8);
read_fn!(readu8, u8);
read_fn!(readi16, i16);
read_fn!(readu16, u16);
read_fn!(readi32, i32);
read_fn!(readu32, u32);
read_fn!(readf32, f32);
read_fn!(readf64, f64);
write_int_fn!(writei8, i8);
write_int_fn!(writeu8, u8);
write_int_fn!(writei16, i16);
write_int_fn!(writeu16, u16);
write_int_fn!(writei32, i32);
write_int_fn!(writeu32, u32);

unsafe fn writef32(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let value = checknumber(l, 3)?;
        if isoutofbounds(offset, len, 4) {
            return Err(oob(l));
        }
        std::ptr::write_unaligned(buf.add(offset as usize) as *mut f32, value as f32);
        Ok(0)
    }
}

unsafe fn writef64(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let value = checknumber(l, 3)?;
        if isoutofbounds(offset, len, 8) {
            return Err(oob(l));
        }
        std::ptr::write_unaligned(buf.add(offset as usize) as *mut f64, value);
        Ok(0)
    }
}

unsafe fn readinteger(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        if isoutofbounds(offset, len, 8) {
            return Err(oob(l));
        }
        pushinteger64(
            l,
            std::ptr::read_unaligned(buf.add(offset as usize) as *const i64),
        );
        Ok(1)
    }
}

unsafe fn writeinteger(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let o = index2addr(l, 3);
        if (*o).tt != T_INTEGER {
            return Err(typeerror(l, 3, "integer"));
        }
        if isoutofbounds(offset, len, 8) {
            return Err(oob(l));
        }
        std::ptr::write_unaligned(buf.add(offset as usize) as *mut i64, (*o).l());
        Ok(0)
    }
}

unsafe fn readstring(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let size = checkinteger(l, 3)?;
        if size < 0 {
            return Err(argerror(l, 3, "size"));
        }
        if isoutofbounds(offset, len, size as u32) {
            return Err(oob(l));
        }
        let bytes = std::slice::from_raw_parts(buf.add(offset as usize), size as usize).to_vec();
        pushlstring(l, &bytes)?;
        Ok(1)
    }
}

unsafe fn writestring(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let val = checklstring(l, 3)?;
        let count = optinteger(l, 4, val.len() as i32)?;
        if count < 0 {
            return Err(argerror(l, 4, "count"));
        }
        if count as usize > val.len() {
            return Err(error_msg(l, "string length overflow"));
        }
        if isoutofbounds(offset, len, count as u32) {
            return Err(oob(l));
        }
        std::ptr::copy_nonoverlapping(val.as_ptr(), buf.add(offset as usize), count as usize);
        Ok(0)
    }
}

unsafe fn len(l: *mut State) -> VResult<i32> {
    unsafe {
        let (_, len) = checkbuffer(l, 1)?;
        pushnumber(l, len as u32 as f64);
        Ok(1)
    }
}

unsafe fn copy(l: *mut State) -> VResult<i32> {
    unsafe {
        let (tbuf, tlen) = checkbuffer(l, 1)?;
        let toffset = checkinteger(l, 2)?;
        let (sbuf, slen) = checkbuffer(l, 3)?;
        let soffset = optinteger(l, 4, 0)?;
        let size = optinteger(l, 5, slen as i32 - soffset)?;
        if size < 0
            || isoutofbounds(soffset, slen, size as u32)
            || isoutofbounds(toffset, tlen, size as u32)
        {
            return Err(oob(l));
        }
        std::ptr::copy(
            sbuf.add(soffset as usize),
            tbuf.add(toffset as usize),
            size as usize,
        );
        Ok(0)
    }
}

unsafe fn fill(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let offset = checkinteger(l, 2)?;
        let value = checkunsigned(l, 3)?;
        let size = optinteger(l, 4, len as i32 - offset)?;
        if size < 0 || isoutofbounds(offset, len, size as u32) {
            return Err(oob(l));
        }
        std::ptr::write_bytes(buf.add(offset as usize), value as u8, size as usize);
        Ok(0)
    }
}

unsafe fn bits_args(l: *mut State) -> VResult<(*mut u8, i64, i32, usize, usize)> {
    unsafe {
        let (buf, len) = checkbuffer(l, 1)?;
        let bitoffset = checknumber(l, 2)? as i64;
        let bitcount = checkinteger(l, 3)?;
        if bitoffset < 0 {
            return Err(oob(l));
        }
        if bitcount as u32 > 32 {
            return Err(error_msg(l, "bit count is out of range of [0; 32]"));
        }
        if (bitoffset + bitcount as i64) as u64 > len as u64 * 8 {
            return Err(oob(l));
        }
        let startbyte = (bitoffset / 8) as usize;
        let endbyte = ((bitoffset + bitcount as i64 + 7) / 8) as usize;
        Ok((buf, bitoffset, bitcount, startbyte, endbyte))
    }
}

unsafe fn readbits(l: *mut State) -> VResult<i32> {
    unsafe {
        let (buf, bitoffset, bitcount, startbyte, endbyte) = bits_args(l)?;
        let mut data: u64 = 0;
        std::ptr::copy_nonoverlapping(
            buf.add(startbyte),
            &mut data as *mut u64 as *mut u8,
            endbyte - startbyte,
        );
        let sub = (bitoffset & 7) as u64;
        let mask = (1u64 << bitcount) - 1;
        pushunsigned(l, ((data >> sub) & mask) as u32);
        Ok(1)
    }
}

unsafe fn writebits(l: *mut State) -> VResult<i32> {
    unsafe {
        let value = checkunsigned(l, 4)?;
        let (buf, bitoffset, bitcount, startbyte, endbyte) = bits_args(l)?;
        let mut data: u64 = 0;
        std::ptr::copy_nonoverlapping(
            buf.add(startbyte),
            &mut data as *mut u64 as *mut u8,
            endbyte - startbyte,
        );
        let sub = (bitoffset & 7) as u64;
        let mask = ((1u64 << bitcount) - 1) << sub;
        data = (data & !mask) | (((value as u64) << sub) & mask);
        std::ptr::copy_nonoverlapping(
            &data as *const u64 as *const u8,
            buf.add(startbyte),
            endbyte - startbyte,
        );
        Ok(0)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "buffer",
            &[
                ("create", create),
                ("fromstring", fromstring),
                ("tostring", tostring),
                ("readi8", readi8),
                ("readu8", readu8),
                ("readi16", readi16),
                ("readu16", readu16),
                ("readi32", readi32),
                ("readu32", readu32),
                ("readf32", readf32),
                ("readf64", readf64),
                ("writei8", writei8),
                ("writeu8", writeu8),
                ("writei16", writei16),
                ("writeu16", writeu16),
                ("writei32", writei32),
                ("writeu32", writeu32),
                ("writef32", writef32),
                ("writef64", writef64),
                ("readstring", readstring),
                ("writestring", writestring),
                ("len", len),
                ("copy", copy),
                ("fill", fill),
                ("readbits", readbits),
                ("writebits", writebits),
                ("readinteger", readinteger),
                ("writeinteger", writeinteger),
            ],
        )?;
        pop(l, 1);
        Ok(())
    }
}
