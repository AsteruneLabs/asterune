use crate::VResult;
use crate::bytecode::*;
use crate::func;
use crate::gc;
use crate::ldo;
use crate::object::*;
use crate::state::*;
use crate::string;
use crate::table;
use crate::value::*;
use crate::vm;

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

#[derive(Debug)]
struct Malformed;

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Malformed> {
        let end = self.offset.checked_add(n).ok_or(Malformed)?;
        let s = self.data.get(self.offset..end).ok_or(Malformed)?;
        self.offset = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, Malformed> {
        Ok(self.bytes(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Malformed> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, Malformed> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> Result<f32, Malformed> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn f64(&mut self) -> Result<f64, Malformed> {
        Ok(f64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn varint(&mut self) -> Result<u32, Malformed> {
        let mut result: u32 = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            if shift < 32 {
                result |= ((byte & 127) as u32) << shift;
            }
            shift += 7;
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
    }
    fn varint64(&mut self) -> Result<u64, Malformed> {
        let mut result: u64 = 0;
        let mut shift = 0;
        loop {
            let byte = self.u8()?;
            if shift < 64 {
                result |= ((byte & 127) as u64) << shift;
            }
            shift += 7;
            if byte & 128 == 0 {
                return Ok(result);
            }
        }
    }
}

enum LoadError {
    Malformed,
    Vm,
}

impl From<Malformed> for LoadError {
    fn from(_: Malformed) -> Self {
        LoadError::Malformed
    }
}

impl From<crate::Status> for LoadError {
    fn from(_: crate::Status) -> Self {
        LoadError::Vm
    }
}

unsafe fn push_error(l: *mut State, msg: String) -> i32 {
    unsafe {
        if checkstack(l, 1).is_err() {
            return 1;
        }
        let s = match string::new_str(l, &msg) {
            Ok(s) => s,
            Err(_) => (*(*l).global).memerrmsg,
        };
        *(*l).top = Value::string(s);
        (*l).top = (*l).top.add(1);
        1
    }
}

/// `luau_load`: loads a chunk and pushes its main function (returns 0), or
/// pushes an error message (returns 1). `env` is 0 for the thread's globals
/// or a stack index of a table to use instead.
pub unsafe fn load(l: *mut State, chunkname: &str, data: &[u8], env: i32) -> i32 {
    unsafe {
        gc::check_gc(l);
        let saved = (*(*l).global).gc.threshold;
        (*(*l).global).gc.threshold = usize::MAX;
        let envt = if env == 0 {
            (*l).gt
        } else {
            (*crate::api::index2addr(l, env)).h()
        };
        let result = load_inner(l, chunkname, data, envt);
        (*(*l).global).gc.threshold = saved;
        match result {
            Ok(r) => r,
            Err(LoadError::Malformed) => push_error(
                l,
                format!(
                    "{}: malformed bytecode",
                    crate::debug::chunkid(chunkname.as_bytes())
                ),
            ),
            Err(LoadError::Vm) => push_error(l, LUA_MEMERRMSG.into()),
        }
    }
}

unsafe fn resolve_import_safe(l: *mut State, envt: *mut Table, k: *const Value, id: u32) -> Value {
    unsafe {
        if (*envt).safeenv == 0 {
            return Value::NIL;
        }
        if checkstack(l, 1).is_err() {
            return Value::NIL;
        }
        *(*l).top = Value::NIL;
        (*l).top = (*l).top.add(1);
        let slot = savestack(l, (*l).top.sub(1));
        let status = ldo::pcall(
            l,
            |l| vm::getimport(l, envt, k, restorestack(l, slot), id, true),
            slot,
            0,
        );
        let v = if status == LUA_OK {
            *restorestack(l, slot)
        } else {
            Value::NIL
        };
        (*l).top = restorestack(l, slot);
        v
    }
}

unsafe fn load_inner(
    l: *mut State,
    chunkname: &str,
    data: &[u8],
    envt: *mut Table,
) -> Result<i32, LoadError> {
    unsafe {
        let mut r = Reader { data, offset: 0 };
        let version = r.u8()?;
        if version == 0 {
            let msg = String::from_utf8_lossy(&data[1..]).into_owned();
            return Ok(push_error(
                l,
                format!("{}{}", crate::debug::chunkid(chunkname.as_bytes()), msg),
            ));
        }
        if (!(LBC_VERSION_MIN..=LBC_VERSION_MAX).contains(&version))
            && version != LBC_VERSION_CLASSES
        {
            return Ok(push_error(
                l,
                format!(
                    "{}: bytecode version mismatch (expected [{}..{}], got {})",
                    crate::debug::chunkid(chunkname.as_bytes()),
                    LBC_VERSION_MIN,
                    LBC_VERSION_MAX,
                    version
                ),
            ));
        }
        let mut typesversion = 0;
        if version >= 4 {
            typesversion = r.u8()?;
            if !(LBC_TYPE_VERSION_MIN..=LBC_TYPE_VERSION_MAX).contains(&typesversion) {
                return Ok(push_error(
                    l,
                    format!(
                        "{}: bytecode type version mismatch (expected [{}..{}], got {})",
                        crate::debug::chunkid(chunkname.as_bytes()),
                        LBC_TYPE_VERSION_MIN,
                        LBC_TYPE_VERSION_MAX,
                        typesversion
                    ),
                ));
            }
        }
        let source = string::new_str(l, chunkname)?;

        let string_count = r.varint()? as usize;
        let mut strings: Vec<*mut LString> = Vec::with_capacity(string_count);
        for _ in 0..string_count {
            let len = r.varint()? as usize;
            strings.push(string::new_lstr(l, r.bytes(len)?)?);
        }
        let read_string =
            |r: &mut Reader, strings: &[*mut LString]| -> Result<*mut LString, Malformed> {
                let id = r.varint()? as usize;
                if id == 0 {
                    Ok(std::ptr::null_mut())
                } else {
                    strings.get(id - 1).copied().ok_or(Malformed)
                }
            };

        if typesversion == 3 {
            let mut index = r.u8()?;
            while index != 0 {
                read_string(&mut r, &strings)?;
                index = r.u8()?;
            }
        }

        let proto_count = r.varint()? as usize;
        let mut protos: Vec<*mut Proto> = Vec::with_capacity(proto_count);
        for i in 0..proto_count {
            let mut proto_size = 0usize;
            if version >= 12 {
                proto_size = r.varint()? as usize;
            }
            let proto_start = r.offset;
            let p = func::new_proto(l)?;
            (*p).source = source;
            (*p).bytecodeid = i as i32;
            (*p).maxstacksize = r.u8()?;
            (*p).numparams = r.u8()?;
            (*p).nups = r.u8()?;
            (*p).is_vararg = r.u8()?;
            if version >= 4 {
                (*p).flags = r.u8()?;
                let typesize = r.varint()? as usize;
                (*p).typeinfo = r.bytes(typesize)?.to_vec();
            }
            let sizecode = r.varint()? as usize;
            let mut code = Vec::with_capacity(sizecode);
            for _ in 0..sizecode {
                code.push(r.u32()?);
            }
            (*p).code = code;

            let sizek = r.varint()? as usize;
            (*p).k = vec![Value::NIL; sizek];
            for j in 0..sizek {
                let tag = r.u8()?;
                let kslot = |idx: usize| -> Result<Value, Malformed> {
                    (*p).k.get(idx).copied().ok_or(Malformed)
                };
                let v = match tag {
                    LBC_CONSTANT_NIL => Value::NIL,
                    LBC_CONSTANT_BOOLEAN => Value::boolean(r.u8()? != 0),
                    LBC_CONSTANT_NUMBER => Value::number(r.f64()?),
                    LBC_CONSTANT_VECTOR => {
                        let (x, y, z, _w) = (r.f32()?, r.f32()?, r.f32()?, r.f32()?);
                        Value::vector(x, y, z)
                    }
                    LBC_CONSTANT_VECTORD => {
                        let (x, y, z, _w) = (r.f64()?, r.f64()?, r.f64()?, r.f64()?);
                        Value::vector(x as f32, y as f32, z as f32)
                    }
                    LBC_CONSTANT_STRING => {
                        let s = read_string(&mut r, &strings)?;
                        if s.is_null() {
                            Value::NIL
                        } else {
                            Value::string(s)
                        }
                    }
                    LBC_CONSTANT_IMPORT => {
                        let iid = r.u32()?;
                        resolve_import_safe(l, envt, (*p).k.as_ptr(), iid)
                    }
                    LBC_CONSTANT_TABLE => {
                        let keys = r.varint()? as i32;
                        let h = table::new(l, 0, keys)?;
                        for _ in 0..keys {
                            let key = kslot(r.varint()? as usize)?;
                            *table::set(l, h, &key)? = Value::number(0.0);
                        }
                        Value::table(h)
                    }
                    LBC_CONSTANT_TABLE_WITH_CONSTANTS => {
                        let keys = r.varint()? as i32;
                        let h = table::new(l, 0, keys)?;
                        let mut nil_keys = Vec::new();
                        for _ in 0..keys {
                            let key_idx = r.varint()? as usize;
                            let key = kslot(key_idx)?;
                            let val = table::set(l, h, &key)?;
                            let constant_idx = r.i32()?;
                            if constant_idx >= 0 {
                                let c = kslot(constant_idx as usize)?;
                                if c.is_nil() {
                                    nil_keys.push(key_idx);
                                } else {
                                    *val = c;
                                    continue;
                                }
                            }
                            *val = Value::number(0.0);
                        }
                        for key_idx in nil_keys {
                            let key = kslot(key_idx)?;
                            *table::set(l, h, &key)? = Value::NIL;
                        }
                        Value::table(h)
                    }
                    LBC_CONSTANT_CLOSURE => {
                        let fid = r.varint()? as usize;
                        let child = *protos.get(fid).ok_or(Malformed)?;
                        let cl = func::new_lclosure(l, (*child).nups as usize, envt, child)?;
                        (*cl).preload = ((*cl).nupvalues > 0) as u8;
                        Value::closure(cl)
                    }
                    LBC_CONSTANT_INTEGER => {
                        let negative = r.u8()? != 0;
                        let magnitude = r.varint64()?;
                        Value::integer(if negative {
                            (!magnitude).wrapping_add(1) as i64
                        } else {
                            magnitude as i64
                        })
                    }
                    LBC_CONSTANT_CLASS_SHAPE => {
                        r.varint()?;
                        let _private_fields = r.u8()?;
                        let private_methods = r.u8()? as u32;
                        let properties = r.varint()?;
                        let methods = r.varint()?;
                        for _ in 0..(properties + methods).saturating_sub(private_methods) {
                            r.varint()?;
                        }
                        Value::NIL
                    }
                    _ => return Err(LoadError::Malformed),
                };
                (*p).k[j] = v;
            }

            let sizep = r.varint()? as usize;
            let mut children = Vec::with_capacity(sizep);
            for _ in 0..sizep {
                let fid = r.varint()? as usize;
                children.push(*protos.get(fid).ok_or(Malformed)?);
            }
            (*p).p = children;
            (*p).linedefined = r.varint()? as i32;
            (*p).debugname = read_string(&mut r, &strings)?;

            let lineinfo = r.u8()?;
            if lineinfo != 0 {
                (*p).linegaplog2 = r.u8()?;
                let sizecode = (*p).code.len();
                let intervals = if sizecode == 0 {
                    0
                } else {
                    ((sizecode - 1) >> (*p).linegaplog2) + 1
                };
                let mut lastoffset: u8 = 0;
                let mut li = Vec::with_capacity(sizecode);
                for _ in 0..sizecode {
                    lastoffset = lastoffset.wrapping_add(r.u8()?);
                    li.push(lastoffset);
                }
                let mut lastline: i32 = 0;
                let mut abs = Vec::with_capacity(intervals);
                for _ in 0..intervals {
                    lastline = lastline.wrapping_add(r.i32()?);
                    abs.push(lastline);
                }
                (*p).lineinfo = li;
                (*p).abslineinfo = abs;
            }

            let debuginfo = r.u8()?;
            if debuginfo != 0 {
                let sizelocvars = r.varint()? as usize;
                let mut locvars = Vec::with_capacity(sizelocvars);
                for _ in 0..sizelocvars {
                    let varname = read_string(&mut r, &strings)?;
                    let startpc = r.varint()? as i32;
                    let endpc = r.varint()? as i32;
                    let reg = r.u8()?;
                    locvars.push(LocVar {
                        varname,
                        startpc,
                        endpc,
                        reg,
                    });
                }
                (*p).locvars = locvars;
                let sizeupvalues = r.varint()? as usize;
                let mut upvalues = Vec::with_capacity(sizeupvalues);
                for _ in 0..sizeupvalues {
                    upvalues.push(read_string(&mut r, &strings)?);
                }
                (*p).upvalues = upvalues;
            }

            if version >= 11 {
                let fbsize = r.varint()?;
                for _ in 0..fbsize {
                    let slottype = r.u8()?;
                    match slottype {
                        LFT_CALLTARGET | LFT_CONSTRUCT => {
                            r.varint()?;
                        }
                        _ => return Err(LoadError::Malformed),
                    }
                }
            }
            if version >= 12 {
                if (*p).flags & LPF_INLINABLE != 0 {
                    r.varint64()?;
                }
                r.offset = proto_start.checked_add(proto_size).ok_or(Malformed)?;
            }
            protos.push(p);
        }

        let mainid = r.varint()? as usize;
        let main = *protos.get(mainid).ok_or(Malformed)?;
        let cl = func::new_lclosure(l, 0, envt, main)?;
        checkstack(l, 1)?;
        *(*l).top = Value::closure(cl);
        (*l).top = (*l).top.add(1);
        Ok(0)
    }
}

pub fn _unused(_: VResult<()>) {}
