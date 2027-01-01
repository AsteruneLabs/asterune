#![allow(dead_code)]

pub const LOP_NOP: u8 = 0;
pub const LOP_BREAK: u8 = 1;
pub const LOP_LOADNIL: u8 = 2;
pub const LOP_LOADB: u8 = 3;
pub const LOP_LOADN: u8 = 4;
pub const LOP_LOADK: u8 = 5;
pub const LOP_MOVE: u8 = 6;
pub const LOP_GETGLOBAL: u8 = 7;
pub const LOP_SETGLOBAL: u8 = 8;
pub const LOP_GETUPVAL: u8 = 9;
pub const LOP_SETUPVAL: u8 = 10;
pub const LOP_CLOSEUPVALS: u8 = 11;
pub const LOP_GETIMPORT: u8 = 12;
pub const LOP_GETTABLE: u8 = 13;
pub const LOP_SETTABLE: u8 = 14;
pub const LOP_GETTABLEKS: u8 = 15;
pub const LOP_SETTABLEKS: u8 = 16;
pub const LOP_GETTABLEN: u8 = 17;
pub const LOP_SETTABLEN: u8 = 18;
pub const LOP_NEWCLOSURE: u8 = 19;
pub const LOP_NAMECALL: u8 = 20;
pub const LOP_CALL: u8 = 21;
pub const LOP_RETURN: u8 = 22;
pub const LOP_JUMP: u8 = 23;
pub const LOP_JUMPBACK: u8 = 24;
pub const LOP_JUMPIF: u8 = 25;
pub const LOP_JUMPIFNOT: u8 = 26;
pub const LOP_JUMPIFEQ: u8 = 27;
pub const LOP_JUMPIFLE: u8 = 28;
pub const LOP_JUMPIFLT: u8 = 29;
pub const LOP_JUMPIFNOTEQ: u8 = 30;
pub const LOP_JUMPIFNOTLE: u8 = 31;
pub const LOP_JUMPIFNOTLT: u8 = 32;
pub const LOP_ADD: u8 = 33;
pub const LOP_SUB: u8 = 34;
pub const LOP_MUL: u8 = 35;
pub const LOP_DIV: u8 = 36;
pub const LOP_MOD: u8 = 37;
pub const LOP_POW: u8 = 38;
pub const LOP_ADDK: u8 = 39;
pub const LOP_SUBK: u8 = 40;
pub const LOP_MULK: u8 = 41;
pub const LOP_DIVK: u8 = 42;
pub const LOP_MODK: u8 = 43;
pub const LOP_POWK: u8 = 44;
pub const LOP_AND: u8 = 45;
pub const LOP_OR: u8 = 46;
pub const LOP_ANDK: u8 = 47;
pub const LOP_ORK: u8 = 48;
pub const LOP_CONCAT: u8 = 49;
pub const LOP_NOT: u8 = 50;
pub const LOP_MINUS: u8 = 51;
pub const LOP_LENGTH: u8 = 52;
pub const LOP_NEWTABLE: u8 = 53;
pub const LOP_DUPTABLE: u8 = 54;
pub const LOP_SETLIST: u8 = 55;
pub const LOP_FORNPREP: u8 = 56;
pub const LOP_FORNLOOP: u8 = 57;
pub const LOP_FORGLOOP: u8 = 58;
pub const LOP_FORGPREP_INEXT: u8 = 59;
pub const LOP_FASTCALL3: u8 = 60;
pub const LOP_FORGPREP_NEXT: u8 = 61;
pub const LOP_NATIVECALL: u8 = 62;
pub const LOP_GETVARARGS: u8 = 63;
pub const LOP_DUPCLOSURE: u8 = 64;
pub const LOP_PREPVARARGS: u8 = 65;
pub const LOP_LOADKX: u8 = 66;
pub const LOP_JUMPX: u8 = 67;
pub const LOP_FASTCALL: u8 = 68;
pub const LOP_COVERAGE: u8 = 69;
pub const LOP_CAPTURE: u8 = 70;
pub const LOP_SUBRK: u8 = 71;
pub const LOP_DIVRK: u8 = 72;
pub const LOP_FASTCALL1: u8 = 73;
pub const LOP_FASTCALL2: u8 = 74;
pub const LOP_FASTCALL2K: u8 = 75;
pub const LOP_FORGPREP: u8 = 76;
pub const LOP_JUMPXEQKNIL: u8 = 77;
pub const LOP_JUMPXEQKB: u8 = 78;
pub const LOP_JUMPXEQKN: u8 = 79;
pub const LOP_JUMPXEQKS: u8 = 80;
pub const LOP_IDIV: u8 = 81;
pub const LOP_IDIVK: u8 = 82;
pub const LOP_GETUDATAKS: u8 = 83;
pub const LOP_SETUDATAKS: u8 = 84;
pub const LOP_NAMECALLUDATA: u8 = 85;
pub const LOP_NEWCLASSMEMBER: u8 = 86;
pub const LOP_CALLFB: u8 = 87;
pub const LOP_CMPPROTO: u8 = 88;
pub const LOP_FASTPCALL: u8 = 89;
pub const LOP_NEWCLASS: u8 = 90;
pub const LOP_CONSTRUCT: u8 = 91;
pub const LOP_FINCONSTRUCT: u8 = 92;
pub const LOP_GETPRIVATEFIELD: u8 = 93;
pub const LOP_SETPRIVATEFIELD: u8 = 94;
pub const LOP__COUNT: u8 = 95;

pub const LBF_NONE: u8 = 0;
pub const LBF_ASSERT: u8 = 1;
pub const LBF_MATH_ABS: u8 = 2;
pub const LBF_MATH_ACOS: u8 = 3;
pub const LBF_MATH_ASIN: u8 = 4;
pub const LBF_MATH_ATAN2: u8 = 5;
pub const LBF_MATH_ATAN: u8 = 6;
pub const LBF_MATH_CEIL: u8 = 7;
pub const LBF_MATH_COSH: u8 = 8;
pub const LBF_MATH_COS: u8 = 9;
pub const LBF_MATH_DEG: u8 = 10;
pub const LBF_MATH_EXP: u8 = 11;
pub const LBF_MATH_FLOOR: u8 = 12;
pub const LBF_MATH_FMOD: u8 = 13;
pub const LBF_MATH_FREXP: u8 = 14;
pub const LBF_MATH_LDEXP: u8 = 15;
pub const LBF_MATH_LOG10: u8 = 16;
pub const LBF_MATH_LOG: u8 = 17;
pub const LBF_MATH_MAX: u8 = 18;
pub const LBF_MATH_MIN: u8 = 19;
pub const LBF_MATH_MODF: u8 = 20;
pub const LBF_MATH_POW: u8 = 21;
pub const LBF_MATH_RAD: u8 = 22;
pub const LBF_MATH_SINH: u8 = 23;
pub const LBF_MATH_SIN: u8 = 24;
pub const LBF_MATH_SQRT: u8 = 25;
pub const LBF_MATH_TANH: u8 = 26;
pub const LBF_MATH_TAN: u8 = 27;
pub const LBF_BIT32_ARSHIFT: u8 = 28;
pub const LBF_BIT32_BAND: u8 = 29;
pub const LBF_BIT32_BNOT: u8 = 30;
pub const LBF_BIT32_BOR: u8 = 31;
pub const LBF_BIT32_BXOR: u8 = 32;
pub const LBF_BIT32_BTEST: u8 = 33;
pub const LBF_BIT32_EXTRACT: u8 = 34;
pub const LBF_BIT32_LROTATE: u8 = 35;
pub const LBF_BIT32_LSHIFT: u8 = 36;
pub const LBF_BIT32_REPLACE: u8 = 37;
pub const LBF_BIT32_RROTATE: u8 = 38;
pub const LBF_BIT32_RSHIFT: u8 = 39;
pub const LBF_TYPE: u8 = 40;
pub const LBF_STRING_BYTE: u8 = 41;
pub const LBF_STRING_CHAR: u8 = 42;
pub const LBF_STRING_LEN: u8 = 43;
pub const LBF_TYPEOF: u8 = 44;
pub const LBF_STRING_SUB: u8 = 45;
pub const LBF_MATH_CLAMP: u8 = 46;
pub const LBF_MATH_SIGN: u8 = 47;
pub const LBF_MATH_ROUND: u8 = 48;
pub const LBF_RAWSET: u8 = 49;
pub const LBF_RAWGET: u8 = 50;
pub const LBF_RAWEQUAL: u8 = 51;
pub const LBF_TABLE_INSERT: u8 = 52;
pub const LBF_TABLE_UNPACK: u8 = 53;
pub const LBF_VECTOR: u8 = 54;
pub const LBF_BIT32_COUNTLZ: u8 = 55;
pub const LBF_BIT32_COUNTRZ: u8 = 56;
pub const LBF_SELECT_VARARG: u8 = 57;
pub const LBF_RAWLEN: u8 = 58;
pub const LBF_BIT32_EXTRACTK: u8 = 59;
pub const LBF_GETMETATABLE: u8 = 60;
pub const LBF_SETMETATABLE: u8 = 61;
pub const LBF_TONUMBER: u8 = 62;
pub const LBF_TOSTRING: u8 = 63;
pub const LBF_BIT32_BYTESWAP: u8 = 64;
pub const LBF_BUFFER_READI8: u8 = 65;
pub const LBF_BUFFER_READU8: u8 = 66;
pub const LBF_BUFFER_WRITEU8: u8 = 67;
pub const LBF_BUFFER_READI16: u8 = 68;
pub const LBF_BUFFER_READU16: u8 = 69;
pub const LBF_BUFFER_WRITEU16: u8 = 70;
pub const LBF_BUFFER_READI32: u8 = 71;
pub const LBF_BUFFER_READU32: u8 = 72;
pub const LBF_BUFFER_WRITEU32: u8 = 73;
pub const LBF_BUFFER_READF32: u8 = 74;
pub const LBF_BUFFER_WRITEF32: u8 = 75;
pub const LBF_BUFFER_READF64: u8 = 76;
pub const LBF_BUFFER_WRITEF64: u8 = 77;
pub const LBF_VECTOR_MAGNITUDE: u8 = 78;
pub const LBF_VECTOR_NORMALIZE: u8 = 79;
pub const LBF_VECTOR_CROSS: u8 = 80;
pub const LBF_VECTOR_DOT: u8 = 81;
pub const LBF_VECTOR_FLOOR: u8 = 82;
pub const LBF_VECTOR_CEIL: u8 = 83;
pub const LBF_VECTOR_ABS: u8 = 84;
pub const LBF_VECTOR_SIGN: u8 = 85;
pub const LBF_VECTOR_CLAMP: u8 = 86;
pub const LBF_VECTOR_MIN: u8 = 87;
pub const LBF_VECTOR_MAX: u8 = 88;
pub const LBF_MATH_LERP: u8 = 89;
pub const LBF_VECTOR_LERP: u8 = 90;
pub const LBF_MATH_ISNAN: u8 = 91;
pub const LBF_MATH_ISINF: u8 = 92;
pub const LBF_MATH_ISFINITE: u8 = 93;
pub const LBF_INTEGER_CREATE: u8 = 94;
pub const LBF_INTEGER_TONUMBER: u8 = 95;
pub const LBF_INTEGER_NEG: u8 = 96;
pub const LBF_INTEGER_ADD: u8 = 97;
pub const LBF_INTEGER_SUB: u8 = 98;
pub const LBF_INTEGER_MUL: u8 = 99;
pub const LBF_INTEGER_DIV: u8 = 100;
pub const LBF_INTEGER_MIN: u8 = 101;
pub const LBF_INTEGER_MAX: u8 = 102;
pub const LBF_INTEGER_REM: u8 = 103;
pub const LBF_INTEGER_IDIV: u8 = 104;
pub const LBF_INTEGER_UDIV: u8 = 105;
pub const LBF_INTEGER_UREM: u8 = 106;
pub const LBF_INTEGER_MOD: u8 = 107;
pub const LBF_INTEGER_CLAMP: u8 = 108;
pub const LBF_INTEGER_BAND: u8 = 109;
pub const LBF_INTEGER_BOR: u8 = 110;
pub const LBF_INTEGER_BNOT: u8 = 111;
pub const LBF_INTEGER_BXOR: u8 = 112;
pub const LBF_INTEGER_LT: u8 = 113;
pub const LBF_INTEGER_LE: u8 = 114;
pub const LBF_INTEGER_ULT: u8 = 115;
pub const LBF_INTEGER_ULE: u8 = 116;
pub const LBF_INTEGER_GT: u8 = 117;
pub const LBF_INTEGER_GE: u8 = 118;
pub const LBF_INTEGER_UGT: u8 = 119;
pub const LBF_INTEGER_UGE: u8 = 120;
pub const LBF_INTEGER_LSHIFT: u8 = 121;
pub const LBF_INTEGER_RSHIFT: u8 = 122;
pub const LBF_INTEGER_ARSHIFT: u8 = 123;
pub const LBF_INTEGER_LROTATE: u8 = 124;
pub const LBF_INTEGER_RROTATE: u8 = 125;
pub const LBF_INTEGER_EXTRACT: u8 = 126;
pub const LBF_INTEGER_BTEST: u8 = 127;
pub const LBF_INTEGER_COUNTRZ: u8 = 128;
pub const LBF_INTEGER_COUNTLZ: u8 = 129;
pub const LBF_INTEGER_BSWAP: u8 = 130;
pub const LBF_BUFFER_READINTEGER: u8 = 131;
pub const LBF_BUFFER_WRITEINTEGER: u8 = 132;
pub const LBF_TABLE_CREATE: u8 = 133;
pub const LBF_TABLE_CLEAR: u8 = 134;
pub const LBF__COUNT: usize = 135;

pub const LBC_VERSION_MIN: u8 = 3;
pub const LBC_VERSION_MAX: u8 = 14;
pub const LBC_VERSION_TARGET: u8 = 13;
pub const LBC_VERSION_CLASSES: u8 = 100;
pub const LBC_TYPE_VERSION_MIN: u8 = 1;
pub const LBC_TYPE_VERSION_MAX: u8 = 3;
pub const LBC_TYPE_VERSION_TARGET: u8 = 3;

pub const LBC_CONSTANT_NIL: u8 = 0;
pub const LBC_CONSTANT_BOOLEAN: u8 = 1;
pub const LBC_CONSTANT_NUMBER: u8 = 2;
pub const LBC_CONSTANT_STRING: u8 = 3;
pub const LBC_CONSTANT_IMPORT: u8 = 4;
pub const LBC_CONSTANT_TABLE: u8 = 5;
pub const LBC_CONSTANT_CLOSURE: u8 = 6;
pub const LBC_CONSTANT_VECTOR: u8 = 7;
pub const LBC_CONSTANT_TABLE_WITH_CONSTANTS: u8 = 8;
pub const LBC_CONSTANT_INTEGER: u8 = 9;
pub const LBC_CONSTANT_CLASS_SHAPE: u8 = 10;
pub const LBC_CONSTANT_VECTORD: u8 = 11;

pub const LBC_TYPE_NIL: u8 = 0;
pub const LBC_TYPE_BOOLEAN: u8 = 1;
pub const LBC_TYPE_NUMBER: u8 = 2;
pub const LBC_TYPE_STRING: u8 = 3;
pub const LBC_TYPE_TABLE: u8 = 4;
pub const LBC_TYPE_FUNCTION: u8 = 5;
pub const LBC_TYPE_THREAD: u8 = 6;
pub const LBC_TYPE_USERDATA: u8 = 7;
pub const LBC_TYPE_VECTOR: u8 = 8;
pub const LBC_TYPE_BUFFER: u8 = 9;
pub const LBC_TYPE_INTEGER: u8 = 10;
pub const LBC_TYPE_CLASS: u8 = 11;
pub const LBC_TYPE_OBJECT: u8 = 12;
pub const LBC_TYPE_ANY: u8 = 15;
pub const LBC_TYPE_TAGGED_USERDATA_BASE: u8 = 64;
pub const LBC_TYPE_TAGGED_USERDATA_END: u8 = 64 + 32;
pub const LBC_TYPE_OPTIONAL_BIT: u8 = 1 << 7;

pub const LCT_VAL: u32 = 0;
pub const LCT_REF: u32 = 1;
pub const LCT_UPVAL: u32 = 2;

pub const LPF_NATIVE_MODULE: u8 = 1 << 0;
pub const LPF_NATIVE_COLD: u8 = 1 << 1;
pub const LPF_NATIVE_FUNCTION: u8 = 1 << 2;
pub const LPF_INLINABLE: u8 = 1 << 3;
pub const LPF_USES_EXPORT: u8 = 1 << 4;

pub const LFT_CALLTARGET: u8 = 0;
pub const LFT_CONSTRUCT: u8 = 1;

#[inline(always)]
pub fn insn_op(i: u32) -> u8 {
    i as u8
}
#[inline(always)]
pub fn insn_a(i: u32) -> u32 {
    (i >> 8) & 0xff
}
#[inline(always)]
pub fn insn_b(i: u32) -> u32 {
    (i >> 16) & 0xff
}
#[inline(always)]
pub fn insn_c(i: u32) -> u32 {
    (i >> 24) & 0xff
}
#[inline(always)]
pub fn insn_d(i: u32) -> i32 {
    (i as i32) >> 16
}
#[inline(always)]
pub fn insn_e(i: u32) -> i32 {
    (i as i32) >> 8
}

pub fn op_length(op: u8) -> usize {
    match op {
        LOP_GETGLOBAL | LOP_SETGLOBAL | LOP_GETIMPORT | LOP_GETTABLEKS | LOP_SETTABLEKS
        | LOP_NAMECALL | LOP_JUMPIFEQ | LOP_JUMPIFLE | LOP_JUMPIFLT | LOP_JUMPIFNOTEQ
        | LOP_JUMPIFNOTLE | LOP_JUMPIFNOTLT | LOP_NEWTABLE | LOP_SETLIST | LOP_FORGLOOP
        | LOP_LOADKX | LOP_FASTCALL2 | LOP_FASTCALL2K | LOP_FASTCALL3 | LOP_JUMPXEQKNIL
        | LOP_JUMPXEQKB | LOP_JUMPXEQKN | LOP_JUMPXEQKS | LOP_GETUDATAKS | LOP_SETUDATAKS
        | LOP_NAMECALLUDATA | LOP_NEWCLASSMEMBER | LOP_CALLFB | LOP_CMPPROTO | LOP_NEWCLASS
        | LOP_CONSTRUCT | LOP_GETPRIVATEFIELD | LOP_SETPRIVATEFIELD => 2,
        _ => 1,
    }
}
