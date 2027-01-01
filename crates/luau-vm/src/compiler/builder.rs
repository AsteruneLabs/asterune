use std::collections::HashMap;
use std::rc::Rc;

use crate::bytecode::*;

#[derive(Clone, Debug)]
pub enum Konst {
    Nil,
    Boolean(bool),
    Number(f64),
    Integer(i64),
    Vector([f32; 4]),
    String(u32),
    Import(u32),
    Table(Vec<(u32, i32)>),
    Closure(u32),
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum KonstKey {
    Nil,
    Boolean(bool),
    Number(u64),
    Integer(i64),
    Vector([u32; 4]),
    String(u32),
    Import(u32),
    Closure(u32),
}

#[derive(Default)]
pub struct FunctionOut {
    pub code: Vec<u32>,
    pub lines: Vec<u32>,
    pub constants: Vec<Konst>,
    const_map: HashMap<KonstKey, u32>,
    pub protos: Vec<u32>,
    pub numparams: u8,
    pub is_vararg: bool,
    pub maxstack: u8,
    pub nups: u8,
    pub flags: u8,
    pub linedefined: u32,
    pub debugname: Option<u32>,
    pub locals: Vec<(u32, u8, u32, u32)>,
    pub upvalue_names: Vec<u32>,
    jumps: Vec<(u32, u32)>,
    has_long_jumps: bool,
    table_map: HashMap<Vec<(u32, i32)>, u32>,
}

pub struct Builder {
    pub functions: Vec<FunctionOut>,
    current: Option<FunctionOut>,
    current_line: u32,
    strings: Vec<Rc<[u8]>>,
    string_map: HashMap<Rc<[u8]>, u32>,
    main: u32,
    pub debug_level: u8,
}

pub struct JumpOverflow;

const MAX_JUMP_DISTANCE: i64 = 1 << 23;

impl Builder {
    pub fn new(debug_level: u8) -> Builder {
        Builder {
            functions: Vec::new(),
            current: None,
            current_line: 0,
            strings: Vec::new(),
            string_map: HashMap::new(),
            main: 0,
            debug_level,
        }
    }

    fn f(&mut self) -> &mut FunctionOut {
        self.current.as_mut().unwrap()
    }

    pub fn begin_function(&mut self, numparams: u8, is_vararg: bool) -> u32 {
        let mut f = FunctionOut::default();
        f.numparams = numparams;
        f.is_vararg = is_vararg;
        self.current = Some(f);
        self.functions.len() as u32
    }

    pub fn end_function(&mut self, maxstack: u8, nups: u8, flags: u8) {
        let mut f = self.current.take().unwrap();
        f.maxstack = maxstack;
        f.nups = nups;
        f.flags = flags;
        self.functions.push(f);
    }

    pub fn set_main(&mut self, id: u32) {
        self.main = id;
    }

    pub fn set_line(&mut self, line: u32) {
        self.current_line = line;
    }

    pub fn set_function_line_defined(&mut self, line: u32) {
        self.f().linedefined = line;
    }

    pub fn set_function_name(&mut self, name: &[u8]) {
        let id = self.add_string(name);
        self.f().debugname = Some(id);
    }

    pub fn push_debug_local(&mut self, name: &[u8], reg: u8, startpc: u32, endpc: u32) {
        let id = self.add_string(name);
        self.f().locals.push((id, reg, startpc, endpc));
    }

    pub fn push_debug_upval(&mut self, name: &[u8]) {
        let id = self.add_string(name);
        self.f().upvalue_names.push(id);
    }

    #[inline]
    fn emit(&mut self, insn: u32) {
        let line = self.current_line;
        let f = self.f();
        f.code.push(insn);
        f.lines.push(line);
    }

    pub fn emit_abc(&mut self, op: u8, a: u8, b: u8, c: u8) {
        self.emit(op as u32 | (a as u32) << 8 | (b as u32) << 16 | (c as u32) << 24);
    }

    pub fn emit_ad(&mut self, op: u8, a: u8, d: i16) {
        self.emit(op as u32 | (a as u32) << 8 | ((d as u16) as u32) << 16);
    }

    pub fn emit_e(&mut self, op: u8, e: i32) {
        self.emit(op as u32 | ((e as u32) << 8));
    }

    pub fn emit_aux(&mut self, aux: u32) {
        self.emit(aux);
    }

    pub fn label(&mut self) -> usize {
        self.f().code.len()
    }

    pub fn debug_pc(&mut self) -> u32 {
        self.f().code.len() as u32
    }

    pub fn instruction_count(&mut self) -> usize {
        self.f().code.len()
    }

    pub fn last_instruction(&mut self) -> u32 {
        *self.f().code.last().unwrap()
    }

    pub fn undo_emit(&mut self) {
        let f = self.f();
        let size = f.code.len() as u32;
        f.locals.retain_mut(|l| {
            if l.2 == size {
                return false;
            }
            if l.3 == size {
                l.3 -= 1;
            }
            true
        });
        f.code.pop();
        f.lines.pop();
    }

    pub fn patch_jump_d(&mut self, label: usize, target: usize) -> Result<(), JumpOverflow> {
        let offset = target as i64 - (label as i64 + 1);
        let f = self.f();
        if offset >= i16::MIN as i64 && offset <= i16::MAX as i64 {
            f.code[label] |= ((offset as i16 as u16) as u32) << 16;
        } else if offset.abs() < MAX_JUMP_DISTANCE {
            f.has_long_jumps = true;
        } else {
            return Err(JumpOverflow);
        }
        f.jumps.push((label as u32, target as u32));
        Ok(())
    }

    pub fn fold_jumps(&mut self) {
        let f = self.f();
        if f.has_long_jumps {
            return;
        }
        let mut jumps = std::mem::take(&mut f.jumps);
        for jump in &mut jumps {
            let label = jump.0 as i64;
            let insn = f.code[label as usize];
            let mut target = label + 1 + insn_d(insn) as i64;
            let mut target_insn = f.code[target as usize];
            while insn_op(target_insn) == LOP_JUMP && insn_d(target_insn) >= 0 {
                target = target + 1 + insn_d(target_insn) as i64;
                target_insn = f.code[target as usize];
            }
            let offset = target - label - 1;
            if insn_op(insn) == LOP_JUMP && insn_op(target_insn) == LOP_RETURN {
                f.code[label as usize] = target_insn;
            } else if offset as i16 as i64 == offset {
                f.code[label as usize] = (insn & 0xffff) | ((offset as i16 as u16) as u32) << 16;
            }
            jump.1 = target as u32;
        }
        f.jumps = jumps;
    }

    pub fn expand_jumps(&mut self) -> Result<(), JumpOverflow> {
        let f = self.f();
        if !f.has_long_jumps {
            return Ok(());
        }
        const CONSERVATIVE: i64 = 32767 / 3;
        f.jumps.sort_by_key(|j| j.0);
        let mut remap = vec![0u32; f.code.len()];
        let mut newcode = Vec::with_capacity(f.code.len());
        let mut newlines = Vec::with_capacity(f.code.len());
        let mut current = 0;
        let mut i = 0;
        while i < f.code.len() {
            let op = insn_op(f.code[i]);
            if current < f.jumps.len() && f.jumps[current].0 as usize == i {
                let offset = f.jumps[current].1 as i64 - f.jumps[current].0 as i64 - 1;
                if offset.abs() >= CONSERVATIVE {
                    newcode.push(LOP_JUMP as u32 | (1 << 16));
                    newcode.push(LOP_JUMPX as u32);
                    newlines.push(f.lines[i]);
                    newlines.push(f.lines[i]);
                }
                current += 1;
            }
            for _ in 0..op_length(op) {
                remap[i] = newcode.len() as u32;
                newcode.push(f.code[i]);
                newlines.push(f.lines[i]);
                i += 1;
            }
        }
        for &(source, target) in &f.jumps {
            let offset = target as i64 - source as i64 - 1;
            let remapped_target = remap
                .get(target as usize)
                .copied()
                .unwrap_or(newcode.len() as u32);
            let newoffset = remapped_target as i64 - remap[source as usize] as i64 - 1;
            if newoffset.abs() + 1 >= MAX_JUMP_DISTANCE {
                return Err(JumpOverflow);
            }
            let at = remap[source as usize] as usize;
            if offset.abs() >= CONSERVATIVE {
                newcode[at - 1] = (newcode[at - 1] & 0xff) | ((newoffset + 1) as u32) << 8;
                newcode[at] = (newcode[at] & 0xffff) | ((-2i16 as u16) as u32) << 16;
            } else {
                newcode[at] = (newcode[at] & 0xffff) | ((newoffset as i16 as u16) as u32) << 16;
            }
        }
        let map = |pc: u32| {
            remap
                .get(pc as usize)
                .copied()
                .unwrap_or(newcode.len() as u32)
        };
        for l in &mut f.locals {
            l.3 = if l.2 != l.3 {
                map(l.3 - 1) + 1
            } else {
                map(l.3)
            };
            l.2 = map(l.2);
        }
        f.code = newcode;
        f.lines = newlines;
        Ok(())
    }

    pub fn patch_skip_c(&mut self, label: usize, target: usize) -> Result<(), JumpOverflow> {
        let offset = target as i64 - (label as i64 + 1);
        if !(0..=255).contains(&offset) {
            return Err(JumpOverflow);
        }
        let f = self.f();
        f.code[label] = (f.code[label] & 0x00ff_ffff) | (offset as u32) << 24;
        Ok(())
    }

    pub fn add_string(&mut self, s: &[u8]) -> u32 {
        if let Some(&id) = self.string_map.get(s) {
            return id;
        }
        let rc: Rc<[u8]> = Rc::from(s);
        self.strings.push(rc.clone());
        let id = self.strings.len() as u32;
        self.string_map.insert(rc, id);

        id
    }

    fn add_constant(&mut self, key: KonstKey, k: Konst) -> i32 {
        let f = self.f();
        if let Some(&id) = f.const_map.get(&key) {
            return id as i32;
        }
        if f.constants.len() >= (1 << 23) {
            return -1;
        }
        let id = f.constants.len() as u32;
        f.constants.push(k);
        f.const_map.insert(key, id);
        id as i32
    }

    pub fn add_constant_nil(&mut self) -> i32 {
        self.add_constant(KonstKey::Nil, Konst::Nil)
    }
    pub fn add_constant_boolean(&mut self, b: bool) -> i32 {
        self.add_constant(KonstKey::Boolean(b), Konst::Boolean(b))
    }
    pub fn add_constant_number(&mut self, n: f64) -> i32 {
        self.add_constant(KonstKey::Number(n.to_bits()), Konst::Number(n))
    }
    pub fn add_constant_integer(&mut self, l: i64) -> i32 {
        self.add_constant(KonstKey::Integer(l), Konst::Integer(l))
    }
    pub fn add_constant_vector(&mut self, v: [f32; 4]) -> i32 {
        let key = KonstKey::Vector([
            v[0].to_bits(),
            v[1].to_bits(),
            v[2].to_bits(),
            v[3].to_bits(),
        ]);
        self.add_constant(key, Konst::Vector(v))
    }
    pub fn add_constant_string(&mut self, s: &[u8]) -> i32 {
        let sid = self.add_string(s);
        self.add_constant(KonstKey::String(sid), Konst::String(sid))
    }
    pub fn add_import(&mut self, iid: u32) -> i32 {
        self.add_constant(KonstKey::Import(iid), Konst::Import(iid))
    }
    pub fn add_constant_closure(&mut self, fid: u32) -> i32 {
        self.add_constant(KonstKey::Closure(fid), Konst::Closure(fid))
    }
    pub fn add_constant_table(&mut self, shape: Vec<(u32, i32)>) -> i32 {
        let f = self.f();
        if let Some(&id) = f.table_map.get(&shape) {
            return id as i32;
        }
        if f.constants.len() >= (1 << 23) {
            return -1;
        }
        let id = f.constants.len() as u32;
        f.table_map.insert(shape.clone(), id);
        f.constants.push(Konst::Table(shape));
        id as i32
    }

    pub fn add_child_function(&mut self, fid: u32) -> i32 {
        let f = self.f();
        if let Some(i) = f.protos.iter().position(|&p| p == fid) {
            return i as i32;
        }
        if f.protos.len() >= 32768 {
            return -1;
        }
        f.protos.push(fid);
        (f.protos.len() - 1) as i32
    }

    pub fn import_id(ids: &[i32]) -> u32 {
        match ids.len() {
            1 => (1 << 30) | ((ids[0] as u32) << 20),
            2 => (2 << 30) | ((ids[0] as u32) << 20) | ((ids[1] as u32) << 10),
            _ => (3 << 30) | ((ids[0] as u32) << 20) | ((ids[1] as u32) << 10) | ids[2] as u32,
        }
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(8);
        out.push(1);
        write_varint(&mut out, self.strings.len() as u32);
        for s in &self.strings {
            write_varint(&mut out, s.len() as u32);
            out.extend_from_slice(s);
        }
        write_varint(&mut out, self.functions.len() as u32);
        for f in &self.functions {
            out.push(f.maxstack);
            out.push(f.numparams);
            out.push(f.nups);
            out.push(f.is_vararg as u8);
            out.push(f.flags);
            write_varint(&mut out, 0);
            write_varint(&mut out, f.code.len() as u32);
            for &insn in &f.code {
                out.extend_from_slice(&insn.to_le_bytes());
            }
            write_varint(&mut out, f.constants.len() as u32);
            for k in &f.constants {
                match k {
                    Konst::Nil => out.push(LBC_CONSTANT_NIL),
                    Konst::Boolean(b) => {
                        out.push(LBC_CONSTANT_BOOLEAN);
                        out.push(*b as u8);
                    }
                    Konst::Number(n) => {
                        out.push(LBC_CONSTANT_NUMBER);
                        out.extend_from_slice(&n.to_le_bytes());
                    }
                    Konst::Integer(l) => {
                        out.push(LBC_CONSTANT_INTEGER);
                        let negative = *l < 0;
                        out.push(negative as u8);
                        let magnitude = if negative {
                            (*l as u64).wrapping_neg()
                        } else {
                            *l as u64
                        };
                        write_varint64(&mut out, magnitude);
                    }
                    Konst::Vector(v) => {
                        out.push(LBC_CONSTANT_VECTOR);
                        for c in v {
                            out.extend_from_slice(&c.to_le_bytes());
                        }
                    }
                    Konst::String(id) => {
                        out.push(LBC_CONSTANT_STRING);
                        write_varint(&mut out, *id);
                    }
                    Konst::Import(iid) => {
                        out.push(LBC_CONSTANT_IMPORT);
                        out.extend_from_slice(&iid.to_le_bytes());
                    }
                    Konst::Table(shape) => {
                        let with_constants = shape.iter().any(|&(_, v)| v >= 0);
                        out.push(if with_constants {
                            LBC_CONSTANT_TABLE_WITH_CONSTANTS
                        } else {
                            LBC_CONSTANT_TABLE
                        });
                        write_varint(&mut out, shape.len() as u32);
                        for &(key, value) in shape {
                            write_varint(&mut out, key);
                            if with_constants {
                                out.extend_from_slice(&value.to_le_bytes());
                            }
                        }
                    }
                    Konst::Closure(fid) => {
                        out.push(LBC_CONSTANT_CLOSURE);
                        write_varint(&mut out, *fid);
                    }
                }
            }
            write_varint(&mut out, f.protos.len() as u32);
            for &p in &f.protos {
                write_varint(&mut out, p);
            }
            write_varint(&mut out, f.linedefined);
            write_varint(&mut out, f.debugname.unwrap_or(0));
            if self.debug_level >= 1 && !f.code.is_empty() && !f.lines.contains(&0) {
                out.push(1);
                write_line_info(&mut out, &f.lines);
            } else {
                out.push(0);
            }
            if self.debug_level >= 2 {
                out.push(1);
                write_varint(&mut out, f.locals.len() as u32);
                for &(name, reg, startpc, endpc) in &f.locals {
                    write_varint(&mut out, name);
                    write_varint(&mut out, startpc);
                    write_varint(&mut out, endpc);
                    out.push(reg);
                }
                write_varint(&mut out, f.upvalue_names.len() as u32);
                for &u in &f.upvalue_names {
                    write_varint(&mut out, u);
                }
            } else {
                out.push(0);
            }
        }
        write_varint(&mut out, self.main);
        out
    }
}

fn write_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let byte = (v & 127) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 128);
    }
}

fn write_varint64(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 127) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 128);
    }
}

fn write_line_info(out: &mut Vec<u8>, lines: &[u32]) {
    let mut gap = 24u8;
    'search: while gap > 0 {
        let span = 1usize << gap;
        for chunk in lines.chunks(span) {
            let min = *chunk.iter().min().unwrap();
            let max = *chunk.iter().max().unwrap();
            if max - min > 255 {
                gap -= 1;
                continue 'search;
            }
        }
        break;
    }
    out.push(gap);
    let span = 1usize << gap;
    let bases: Vec<u32> = lines
        .chunks(span)
        .map(|c| *c.iter().min().unwrap())
        .collect();
    let mut last: u8 = 0;
    for (i, &line) in lines.iter().enumerate() {
        let offset = (line - bases[i >> gap]) as u8;
        out.push(offset.wrapping_sub(last));
        last = offset;
    }
    let mut last_line: i32 = 0;
    for &base in &bases {
        out.extend_from_slice(&(base as i32).wrapping_sub(last_line).to_le_bytes());
        last_line = base as i32;
    }
}

pub fn string_hash(s: &[u8]) -> u32 {
    crate::string::hash(s)
}
