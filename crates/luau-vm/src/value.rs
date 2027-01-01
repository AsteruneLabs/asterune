use crate::object::{Buffer, Closure, GcHeader, LString, Proto, Table, Udata, UpVal};
use crate::state::State;

pub type Tag = u32;

// Order matches upstream `lua_Type` (vectors are floats): every tag below
// STRING is a value type, every tag from STRING up is a GC object.
pub const T_NIL: Tag = 0;
pub const T_BOOLEAN: Tag = 1;
pub const T_LIGHTUSERDATA: Tag = 2;
pub const T_NUMBER: Tag = 3;
pub const T_INTEGER: Tag = 4;
pub const T_VECTOR: Tag = 5;
pub const T_STRING: Tag = 6;
pub const T_TABLE: Tag = 7;
pub const T_FUNCTION: Tag = 8;
pub const T_USERDATA: Tag = 9;
pub const T_THREAD: Tag = 10;
pub const T_BUFFER: Tag = 11;
pub const T_CLASS: Tag = 12;
pub const T_OBJECT: Tag = 13;
pub const T_DEADKEY: Tag = 14;
pub const T_PROTO: Tag = 15;
pub const T_UPVAL: Tag = 16;
pub const T_COUNT: usize = T_DEADKEY as usize;
pub const T_NONE: i32 = -1;

pub const TYPE_NAMES: [&str; T_COUNT] = [
    "nil", "boolean", "userdata", "number", "integer", "vector", "string", "table", "function",
    "userdata", "thread", "buffer", "class", "object",
];

pub const LU_TAG_ITERATOR: u32 = 128;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    pub v: u64,
    pub extra: u32,
    pub tt: Tag,
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.tt {
            T_NIL => write!(f, "nil"),
            T_BOOLEAN => write!(f, "{}", self.b()),
            T_NUMBER => write!(f, "{}", self.n()),
            T_INTEGER => write!(f, "{}i", self.l()),
            T_VECTOR => write!(f, "{:?}", self.vec()),
            T_STRING => write!(f, "{:?}", unsafe { (*self.ts()).as_str_lossy() }),
            tt => write!(
                f,
                "<{} {:#x}>",
                TYPE_NAMES.get(tt as usize).unwrap_or(&"?"),
                self.v
            ),
        }
    }
}

#[inline(always)]
pub unsafe fn copy_value(dst: *mut Value, src: *const Value) {
    unsafe {
        let (s, d) = (src as *const u64, dst as *mut u64);
        let (first, second) = (s.read_volatile(), s.add(1).read_volatile());
        d.write(first);
        d.add(1).write(second);
    }
}

impl Value {
    pub const NIL: Value = Value {
        v: 0,
        extra: 0,
        tt: T_NIL,
    };
    pub const TRUE: Value = Value {
        v: 1,
        extra: 0,
        tt: T_BOOLEAN,
    };
    pub const FALSE: Value = Value {
        v: 0,
        extra: 0,
        tt: T_BOOLEAN,
    };

    #[inline(always)]
    pub fn number(n: f64) -> Value {
        Value {
            v: n.to_bits(),
            extra: 0,
            tt: T_NUMBER,
        }
    }
    #[inline(always)]
    pub fn integer(l: i64) -> Value {
        Value {
            v: l as u64,
            extra: 0,
            tt: T_INTEGER,
        }
    }
    #[inline(always)]
    pub fn boolean(b: bool) -> Value {
        Value {
            v: b as u64,
            extra: 0,
            tt: T_BOOLEAN,
        }
    }
    #[inline(always)]
    pub fn vector_ptr(&self) -> *const f32 {
        self as *const Value as *const f32
    }

    pub fn vector(x: f32, y: f32, z: f32) -> Value {
        Value {
            v: (x.to_bits() as u64) | ((y.to_bits() as u64) << 32),
            extra: z.to_bits(),
            tt: T_VECTOR,
        }
    }
    #[inline(always)]
    pub fn light(p: *mut std::ffi::c_void, tag: u32) -> Value {
        Value {
            v: p as u64,
            extra: tag,
            tt: T_LIGHTUSERDATA,
        }
    }
    #[inline(always)]
    pub fn gc<T>(p: *mut T, tt: Tag) -> Value {
        Value {
            v: p as u64,
            extra: 0,
            tt,
        }
    }
    #[inline(always)]
    pub fn string(s: *mut LString) -> Value {
        Value::gc(s, T_STRING)
    }
    #[inline(always)]
    pub fn table(t: *mut Table) -> Value {
        Value::gc(t, T_TABLE)
    }
    #[inline(always)]
    pub fn closure(c: *mut Closure) -> Value {
        Value::gc(c, T_FUNCTION)
    }
    #[inline(always)]
    pub fn userdata(u: *mut Udata) -> Value {
        Value::gc(u, T_USERDATA)
    }
    #[inline(always)]
    pub fn thread(l: *mut State) -> Value {
        Value::gc(l, T_THREAD)
    }
    #[inline(always)]
    pub fn buffer(b: *mut Buffer) -> Value {
        Value::gc(b, T_BUFFER)
    }
    #[inline(always)]
    pub fn upval(u: *mut UpVal) -> Value {
        Value::gc(u, T_UPVAL)
    }

    #[inline(always)]
    pub fn is_nil(&self) -> bool {
        self.tt == T_NIL
    }
    #[inline(always)]
    pub fn is_number(&self) -> bool {
        self.tt == T_NUMBER
    }
    #[inline(always)]
    pub fn is_string(&self) -> bool {
        self.tt == T_STRING
    }
    #[inline(always)]
    pub fn is_table(&self) -> bool {
        self.tt == T_TABLE
    }
    #[inline(always)]
    pub fn is_function(&self) -> bool {
        self.tt == T_FUNCTION
    }
    #[inline(always)]
    pub fn is_userdata(&self) -> bool {
        self.tt == T_USERDATA
    }
    #[inline(always)]
    pub fn is_vector(&self) -> bool {
        self.tt == T_VECTOR
    }
    #[inline(always)]
    pub fn is_boolean(&self) -> bool {
        self.tt == T_BOOLEAN
    }
    #[inline(always)]
    pub fn is_collectable(&self) -> bool {
        self.tt >= T_STRING
    }
    #[inline(always)]
    pub fn is_false(&self) -> bool {
        self.tt == T_NIL || (self.tt == T_BOOLEAN && self.v as u32 == 0)
    }

    #[inline(always)]
    pub fn n(&self) -> f64 {
        f64::from_bits(self.v)
    }
    #[inline(always)]
    pub fn l(&self) -> i64 {
        self.v as i64
    }
    #[inline(always)]
    pub fn b(&self) -> bool {
        self.v as u32 != 0
    }
    #[inline(always)]
    pub fn p(&self) -> *mut std::ffi::c_void {
        self.v as *mut std::ffi::c_void
    }
    #[inline(always)]
    pub fn light_tag(&self) -> u32 {
        self.extra
    }
    #[inline(always)]
    pub fn vec(&self) -> [f32; 3] {
        [
            f32::from_bits(self.v as u32),
            f32::from_bits((self.v >> 32) as u32),
            f32::from_bits(self.extra),
        ]
    }
    #[inline(always)]
    pub fn gco(&self) -> *mut GcHeader {
        self.v as *mut GcHeader
    }
    #[inline(always)]
    pub fn ts(&self) -> *mut LString {
        self.v as *mut LString
    }
    #[inline(always)]
    pub fn h(&self) -> *mut Table {
        self.v as *mut Table
    }
    #[inline(always)]
    pub fn cl(&self) -> *mut Closure {
        self.v as *mut Closure
    }
    #[inline(always)]
    pub fn u(&self) -> *mut Udata {
        self.v as *mut Udata
    }
    #[inline(always)]
    pub fn th(&self) -> *mut State {
        self.v as *mut State
    }
    #[inline(always)]
    pub fn buf(&self) -> *mut Buffer {
        self.v as *mut Buffer
    }
    #[inline(always)]
    pub fn uv(&self) -> *mut UpVal {
        self.v as *mut UpVal
    }
    #[inline(always)]
    pub fn proto(&self) -> *mut Proto {
        self.v as *mut Proto
    }

    #[inline(always)]
    pub fn set_n(&mut self, n: f64) {
        self.v = n.to_bits();
        self.tt = T_NUMBER;
    }

    #[inline]
    pub fn raw_equal(&self, other: &Value) -> bool {
        if self.tt != other.tt {
            return false;
        }
        match self.tt {
            T_NIL => true,
            T_NUMBER => self.n() == other.n(),
            T_VECTOR => {
                let (a, b) = (self.vec(), other.vec());
                a[0] == b[0] && a[1] == b[1] && a[2] == b[2]
            }
            T_BOOLEAN => self.b() == other.b(),
            T_LIGHTUSERDATA => self.v == other.v && self.extra == other.extra,
            _ => self.v == other.v,
        }
    }
}

pub fn type_name(tt: i32) -> &'static str {
    if tt < 0 {
        "no value"
    } else {
        TYPE_NAMES.get(tt as usize).copied().unwrap_or("?")
    }
}
