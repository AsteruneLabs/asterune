use crate::api::*;
use crate::state::*;
use crate::value::*;
use crate::{Status, VResult};

const L_ESC: u8 = b'%';
const SPECIALS: &[u8] = b"^$*+?.([%-";
const MAXCAPTURES: usize = 32;
const CAP_UNFINISHED: isize = -1;
const CAP_POSITION: isize = -2;

fn posrelat(pos: i32, len: usize) -> i32 {
    let pos = if pos < 0 { pos + len as i32 + 1 } else { pos };
    pos.max(0)
}

unsafe fn str_len(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        pushinteger(l, s.len() as i32);
        Ok(1)
    }
}

unsafe fn str_sub(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len();
        let mut start = posrelat(checkinteger(l, 2)?, len);
        let mut end = posrelat(optinteger(l, 3, -1)?, len);
        if start < 1 {
            start = 1;
        }
        if end > len as i32 {
            end = len as i32;
        }
        if start <= end {
            let sub = &s[(start - 1) as usize..end as usize];
            let sub = sub.to_vec();
            pushlstring(l, &sub)?;
        } else {
            pushstring(l, "")?;
        }
        Ok(1)
    }
}

unsafe fn str_reverse(l: *mut State) -> VResult<i32> {
    unsafe {
        let mut s = checklstring(l, 1)?.to_vec();
        s.reverse();
        pushlstring(l, &s)?;
        Ok(1)
    }
}

unsafe fn str_lower(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?.to_ascii_lowercase();
        pushlstring(l, &s)?;
        Ok(1)
    }
}

unsafe fn str_upper(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?.to_ascii_uppercase();
        pushlstring(l, &s)?;
        Ok(1)
    }
}

unsafe fn str_rep(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let n = checkinteger(l, 2)?;
        if n <= 0 {
            pushstring(l, "")?;
            return Ok(1);
        }
        if s.len() > crate::string::MAXSSIZE / n as usize {
            return Err(error_msg(l, "resulting string too large"));
        }
        let out = s.repeat(n as usize);
        pushlstring(l, &out)?;
        Ok(1)
    }
}

unsafe fn str_byte(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = checklstring(l, 1)?;
        let len = s.len();
        let mut posi = posrelat(optinteger(l, 2, 1)?, len);
        let mut pose = posrelat(optinteger(l, 3, posi)?, len);
        if posi <= 0 {
            posi = 1;
        }
        if pose as usize > len {
            pose = len as i32;
        }
        if posi > pose {
            return Ok(0);
        }
        let n = pose - posi + 1;
        if posi.checked_add(n).is_none() {
            return Err(error_msg(l, "string slice too long"));
        }
        checkstack_msg(l, n, "string slice too long")?;
        let s = (*crate::api::index2addr(l, 1)).ts();
        for i in 0..n {
            pushinteger(l, (*s).as_bytes()[(posi + i - 1) as usize] as i32);
        }
        Ok(n)
    }
}

unsafe fn str_char(l: *mut State) -> VResult<i32> {
    unsafe {
        let n = gettop(l);
        let mut out = Vec::with_capacity(n as usize);
        for i in 1..=n {
            let c = checkinteger(l, i)?;
            if c as u8 as i32 != c {
                return Err(argerror(l, i, "invalid value"));
            }
            out.push(c as u8);
        }
        pushlstring(l, &out)?;
        Ok(1)
    }
}

struct MatchState<'a> {
    matchdepth: i32,
    src: &'a [u8],
    pat: &'a [u8],
    l: *mut State,
    level: usize,
    capture: [(usize, isize); MAXCAPTURES],
}

fn c_isalpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}
fn c_ispunct(c: u8) -> bool {
    c.is_ascii_punctuation()
}
fn c_isspace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn match_class(c: u8, cl: u8) -> bool {
    let res = match cl.to_ascii_lowercase() {
        b'a' => c_isalpha(c),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c_ispunct(c),
        b's' => c_isspace(c),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        b'z' => c == 0,
        _ => return cl == c,
    };
    if cl.is_ascii_lowercase() { res } else { !res }
}

impl MatchState<'_> {
    fn required_first(&self) -> Option<usize> {
        let p = self.pat;
        let end = match *p.first()? {
            b'(' | b')' | b'.' | b'*' | b'+' | b'?' | b'-' | b'^' | b'$' => return None,
            L_ESC => {
                if matches!(p.get(1)?, b'b' | b'f' | b'0'..=b'9') {
                    return None;
                }
                2
            }
            b'[' => {
                let mut at = if p.get(1) == Some(&b'^') { 2 } else { 1 };
                loop {
                    let c = *p.get(at)?;
                    at += 1;
                    if c == L_ESC {
                        at += 1;
                    }
                    if *p.get(at)? == b']' {
                        break at + 1;
                    }
                }
            }
            _ => 1,
        };
        (!matches!(p.get(end), Some(b'*' | b'?' | b'-'))).then_some(end)
    }

    fn next_candidate(&self, mut s: usize, end: usize) -> usize {
        if end == 1 && self.pat[0] != b'[' {
            if self.src.get(s) == Some(&self.pat[0]) {
                return s;
            }
            let rest = &self.src[s.min(self.src.len())..];
            return match memchr::memchr(self.pat[0], rest) {
                Some(at) => s + at,
                None => self.src.len(),
            };
        }
        while s < self.src.len() && !self.singlematch(s, 0, end) {
            s += 1;
        }
        s.min(self.src.len())
    }

    unsafe fn error(&self, msg: &str) -> Status {
        unsafe { error_msg(self.l, msg) }
    }

    fn pat(&self, i: usize) -> u8 {
        self.pat.get(i).copied().unwrap_or(0)
    }

    unsafe fn check_capture(&self, l: u8) -> VResult<usize> {
        unsafe {
            let l = l as i32 - b'1' as i32;
            if l < 0 || l as usize >= self.level || self.capture[l as usize].1 == CAP_UNFINISHED {
                return Err(self.error(&format!("invalid capture index %{}", l + 1)));
            }
            Ok(l as usize)
        }
    }

    unsafe fn capture_to_close(&self) -> VResult<usize> {
        unsafe {
            let mut level = self.level as isize - 1;
            while level >= 0 {
                if self.capture[level as usize].1 == CAP_UNFINISHED {
                    return Ok(level as usize);
                }
                level -= 1;
            }
            Err(self.error("invalid pattern capture"))
        }
    }

    unsafe fn classend(&self, mut p: usize) -> VResult<usize> {
        unsafe {
            let c = self.pat(p);
            p += 1;
            match c {
                L_ESC => {
                    if p == self.pat.len() {
                        return Err(self.error("malformed pattern (ends with '%')"));
                    }
                    Ok(p + 1)
                }
                b'[' => {
                    if self.pat(p) == b'^' {
                        p += 1;
                    }
                    loop {
                        if p == self.pat.len() {
                            return Err(self.error("malformed pattern (missing ']')"));
                        }
                        let c = self.pat(p);
                        p += 1;
                        if c == L_ESC && p < self.pat.len() {
                            p += 1;
                        }
                        if self.pat(p) == b']' {
                            break;
                        }
                    }
                    Ok(p + 1)
                }
                _ => Ok(p),
            }
        }
    }

    fn matchbracketclass(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let mut sig = true;
        if self.pat(p + 1) == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if self.pat(p) == L_ESC {
                p += 1;
                if match_class(c, self.pat(p)) {
                    return sig;
                }
            } else if self.pat(p + 1) == b'-' && p + 2 < ec {
                p += 2;
                if self.pat(p - 2) <= c && c <= self.pat(p) {
                    return sig;
                }
            } else if self.pat(p) == c {
                return sig;
            }
        }
        !sig
    }

    fn singlematch(&self, s: usize, p: usize, ep: usize) -> bool {
        if s >= self.src.len() {
            return false;
        }
        let c = self.src[s];
        match self.pat(p) {
            b'.' => true,
            L_ESC => match_class(c, self.pat(p + 1)),
            b'[' => self.matchbracketclass(c, p, ep - 1),
            pc => pc == c,
        }
    }

    unsafe fn matchbalance(&self, s: usize, p: usize) -> VResult<Option<usize>> {
        unsafe {
            if p + 1 >= self.pat.len() {
                return Err(self.error("malformed pattern (missing arguments to '%b')"));
            }
            if s >= self.src.len() || self.src[s] != self.pat(p) {
                return Ok(None);
            }
            let b = self.pat(p);
            let e = self.pat(p + 1);
            let mut cont = 1;
            let mut s = s + 1;
            while s < self.src.len() {
                if self.src[s] == e {
                    cont -= 1;
                    if cont == 0 {
                        return Ok(Some(s + 1));
                    }
                } else if self.src[s] == b {
                    cont += 1;
                }
                s += 1;
            }
            Ok(None)
        }
    }

    unsafe fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> VResult<Option<usize>> {
        unsafe {
            let mut i: isize = 0;
            while self.singlematch(s + i as usize, p, ep) {
                i += 1;
            }
            while i >= 0 {
                if let Some(res) = self.do_match(s + i as usize, ep + 1)? {
                    return Ok(Some(res));
                }
                i -= 1;
            }
            Ok(None)
        }
    }

    unsafe fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> VResult<Option<usize>> {
        unsafe {
            loop {
                if let Some(res) = self.do_match(s, ep + 1)? {
                    return Ok(Some(res));
                } else if self.singlematch(s, p, ep) {
                    s += 1;
                } else {
                    return Ok(None);
                }
            }
        }
    }

    unsafe fn start_capture(&mut self, s: usize, p: usize, what: isize) -> VResult<Option<usize>> {
        unsafe {
            let level = self.level;
            if level >= MAXCAPTURES {
                return Err(self.error("too many captures"));
            }
            self.capture[level] = (s, what);
            self.level = level + 1;
            let res = self.do_match(s, p)?;
            if res.is_none() {
                self.level -= 1;
            }
            Ok(res)
        }
    }

    unsafe fn end_capture(&mut self, s: usize, p: usize) -> VResult<Option<usize>> {
        unsafe {
            let l = self.capture_to_close()?;
            self.capture[l].1 = s as isize - self.capture[l].0 as isize;
            let res = self.do_match(s, p)?;
            if res.is_none() {
                self.capture[l].1 = CAP_UNFINISHED;
            }
            Ok(res)
        }
    }

    unsafe fn match_capture(&self, s: usize, l: u8) -> VResult<Option<usize>> {
        unsafe {
            let l = self.check_capture(l)?;
            let (init, len) = self.capture[l];
            let len = len as usize;
            if self.src.len() - s >= len && self.src[init..init + len] == self.src[s..s + len] {
                Ok(Some(s + len))
            } else {
                Ok(None)
            }
        }
    }

    unsafe fn do_match(&mut self, mut s: usize, mut p: usize) -> VResult<Option<usize>> {
        unsafe {
            if self.matchdepth == 0 {
                return Err(self.error("pattern too complex"));
            }
            self.matchdepth -= 1;
            if let Some(interrupt) = (*(*self.l).global).cb.interrupt
                && crate::vm::safepoint_due(self.l)
            {
                let g = (*self.l).global;
                (*g).interrupt_countdown = (*g).interrupt_stride - 1;
                (*self.l).n_ccalls += 1;
                let r = crate::ldo::catch(|| interrupt(self.l, -1));
                (*self.l).n_ccalls -= 1;
                r?;
            }
            let result: Option<usize>;
            loop {
                if p == self.pat.len() {
                    result = Some(s);
                    break;
                }
                match self.pat(p) {
                    b'(' => {
                        result = if self.pat(p + 1) == b')' {
                            self.start_capture(s, p + 2, CAP_POSITION)?
                        } else {
                            self.start_capture(s, p + 1, CAP_UNFINISHED)?
                        };
                        break;
                    }
                    b')' => {
                        result = self.end_capture(s, p + 1)?;
                        break;
                    }
                    b'$' if p + 1 == self.pat.len() => {
                        result = if s == self.src.len() { Some(s) } else { None };
                        break;
                    }
                    L_ESC if self.pat(p + 1) == b'b' => match self.matchbalance(s, p + 2)? {
                        Some(ns) => {
                            s = ns;
                            p += 4;
                            continue;
                        }
                        None => {
                            result = None;
                            break;
                        }
                    },
                    L_ESC if self.pat(p + 1) == b'f' => {
                        p += 2;
                        if self.pat(p) != b'[' {
                            return Err(self.error("missing '[' after '%f' in pattern"));
                        }
                        let ep = self.classend(p)?;
                        let previous = if s == 0 { 0 } else { self.src[s - 1] };
                        let current = self.src.get(s).copied().unwrap_or(0);
                        if !self.matchbracketclass(previous, p, ep - 1)
                            && self.matchbracketclass(current, p, ep - 1)
                        {
                            p = ep;
                            continue;
                        }
                        result = None;
                        break;
                    }
                    L_ESC if self.pat(p + 1).is_ascii_digit() => {
                        match self.match_capture(s, self.pat(p + 1))? {
                            Some(ns) => {
                                s = ns;
                                p += 2;
                                continue;
                            }
                            None => {
                                result = None;
                                break;
                            }
                        }
                    }
                    _ => {
                        let ep = self.classend(p)?;
                        let epc = self.pat(ep);
                        if !self.singlematch(s, p, ep) {
                            if epc == b'*' || epc == b'?' || epc == b'-' {
                                p = ep + 1;
                                continue;
                            }
                            result = None;
                            break;
                        }
                        match epc {
                            b'?' => {
                                if let Some(res) = self.do_match(s + 1, ep + 1)? {
                                    result = Some(res);
                                    break;
                                }
                                p = ep + 1;
                                continue;
                            }
                            b'+' => {
                                result = self.max_expand(s + 1, p, ep)?;
                                break;
                            }
                            b'*' => {
                                result = self.max_expand(s, p, ep)?;
                                break;
                            }
                            b'-' => {
                                result = self.min_expand(s, p, ep)?;
                                break;
                            }
                            _ => {
                                s += 1;
                                p = ep;
                                continue;
                            }
                        }
                    }
                }
            }
            self.matchdepth += 1;
            Ok(result)
        }
    }

    unsafe fn push_onecapture(&self, i: usize, s: usize, e: usize) -> VResult<()> {
        unsafe {
            if i >= self.level {
                if i == 0 {
                    pushlstring(self.l, &self.src[s..e])?;
                } else {
                    return Err(self.error("invalid capture index"));
                }
            } else {
                let (init, len) = self.capture[i];
                if len == CAP_UNFINISHED {
                    return Err(self.error("unfinished capture"));
                }
                if len == CAP_POSITION {
                    pushinteger(self.l, init as i32 + 1);
                } else {
                    pushlstring(self.l, &self.src[init..init + len as usize])?;
                }
            }
            Ok(())
        }
    }

    unsafe fn push_captures(&self, s: Option<usize>, e: usize) -> VResult<i32> {
        unsafe {
            let nlevels = if self.level == 0 && s.is_some() {
                1
            } else {
                self.level
            };
            checkstack_msg(self.l, nlevels as i32, "too many captures")?;
            for i in 0..nlevels {
                self.push_onecapture(i, s.unwrap_or(0), e)?;
            }
            Ok(nlevels as i32)
        }
    }
}

fn nospecials(p: &[u8]) -> bool {
    !p.iter().any(|c| SPECIALS.contains(c))
}

fn lmemfind(s1: &[u8], s2: &[u8]) -> Option<usize> {
    if s2.is_empty() {
        return Some(0);
    }
    if s2.len() > s1.len() {
        return None;
    }
    s1.windows(s2.len()).position(|w| w == s2)
}

/// Copies a stack string so patterns can borrow it while the stack changes.
/// Strings are immutable and interned, so the bytes stay valid while the
/// argument stays on the stack.
unsafe fn arg_bytes<'a>(l: *mut State, idx: i32) -> VResult<&'a [u8]> {
    unsafe { checklstring(l, idx) }
}

unsafe fn str_find_aux(l: *mut State, find: bool) -> VResult<i32> {
    unsafe {
        let s = arg_bytes(l, 1)?;
        let mut p = arg_bytes(l, 2)?;
        let ls = s.len();
        let mut init = posrelat(optinteger(l, 3, 1)?, ls);
        if init < 1 {
            init = 1;
        } else if init > ls as i32 + 1 {
            pushnil(l);
            return Ok(1);
        }
        if find && (toboolean(l, 4) || nospecials(p)) {
            if let Some(i) = lmemfind(&s[(init - 1) as usize..], p) {
                let start = init as usize - 1 + i;
                pushinteger(l, start as i32 + 1);
                pushinteger(l, (start + p.len()) as i32);
                return Ok(2);
            }
        } else {
            let mut s1 = (init - 1) as usize;
            let anchor = p.first() == Some(&b'^');
            if anchor {
                p = &p[1..];
            }
            let mut ms = MatchState {
                matchdepth: LUAI_MAXCCALLS as i32,
                src: s,
                pat: p,
                l,
                level: 0,
                capture: [(0, 0); MAXCAPTURES],
            };
            let first = if anchor { None } else { ms.required_first() };
            loop {
                ms.level = 0;
                if let Some(end) = first {
                    s1 = ms.next_candidate(s1, end);
                    if s1 == s.len() {
                        break;
                    }
                }
                if let Some(res) = ms.do_match(s1, 0)? {
                    if find {
                        pushinteger(l, s1 as i32 + 1);
                        pushinteger(l, res as i32);
                        return Ok(ms.push_captures(None, 0)? + 2);
                    } else {
                        return ms.push_captures(Some(s1), res);
                    }
                }
                let cont = s1 < s.len() && !anchor;
                s1 += 1;
                if !cont {
                    break;
                }
            }
        }
        pushnil(l);
        Ok(1)
    }
}

unsafe fn str_find(l: *mut State) -> VResult<i32> {
    unsafe { str_find_aux(l, true) }
}

unsafe fn str_match(l: *mut State) -> VResult<i32> {
    unsafe { str_find_aux(l, false) }
}

unsafe fn gmatch_aux(l: *mut State) -> VResult<i32> {
    unsafe {
        let s = (*(*index2addr(l, upvalueindex(1))).ts()).as_bytes();
        let p = (*(*index2addr(l, upvalueindex(2))).ts()).as_bytes();
        let start = tonumber(l, upvalueindex(3)) as usize;
        let mut ms = MatchState {
            matchdepth: LUAI_MAXCCALLS as i32,
            src: s,
            pat: p,
            l,
            level: 0,
            capture: [(0, 0); MAXCAPTURES],
        };
        let mut src = start;
        let first = ms.required_first();
        while src <= s.len() {
            ms.level = 0;
            if let Some(end) = first {
                src = ms.next_candidate(src, end);
                if src == s.len() {
                    break;
                }
            }
            if let Some(e) = ms.do_match(src, 0)? {
                let mut newstart = e;
                if e == src {
                    newstart += 1;
                }
                pushinteger(l, newstart as i32);
                replace(l, upvalueindex(3));
                return ms.push_captures(Some(src), e);
            }
            src += 1;
        }
        Ok(0)
    }
}

unsafe fn gmatch(l: *mut State) -> VResult<i32> {
    unsafe {
        checklstring(l, 1)?;
        checklstring(l, 2)?;
        settop(l, 2);
        pushinteger(l, 0);
        pushcclosurek(l, gmatch_aux, "", 3, None)?;
        Ok(1)
    }
}

unsafe fn add_s(ms: &MatchState, b: &mut Vec<u8>, s: usize, e: usize) -> VResult<()> {
    unsafe {
        let news = (*tolstring(ms.l, 3)?.unwrap()).as_bytes();
        let mut i = 0;
        while i < news.len() {
            if news[i] != L_ESC {
                b.push(news[i]);
            } else {
                i += 1;
                let c = news.get(i).copied().unwrap_or(0);
                if !c.is_ascii_digit() {
                    if c != L_ESC {
                        return Err(ms.error("invalid use of '%' in replacement string"));
                    }
                    b.push(c);
                } else if c == b'0' {
                    b.extend_from_slice(&ms.src[s..e]);
                } else {
                    ms.push_onecapture((c - b'1') as usize, s, e)?;
                    let v = tolstring(ms.l, -1)?.unwrap();
                    b.extend_from_slice((*v).as_bytes());
                    pop(ms.l, 1);
                }
            }
            i += 1;
        }
        Ok(())
    }
}

unsafe fn add_value(ms: &MatchState, b: &mut Vec<u8>, s: usize, e: usize, tr: i32) -> VResult<()> {
    unsafe {
        let l = ms.l;
        match tr as u32 {
            T_FUNCTION => {
                pushvalue(l, 3);
                let n = ms.push_captures(Some(s), e)?;
                call(l, n, 1)?;
            }
            T_TABLE => {
                ms.push_onecapture(0, s, e)?;
                gettable(l, 3)?;
            }
            _ => return add_s(ms, b, s, e),
        }
        if !toboolean(l, -1) {
            pop(l, 1);
            pushlstring(l, &ms.src[s..e])?;
        } else if !isstring(l, -1) {
            let tn = typename_at(l, -1);
            return Err(error_msg(l, &format!("invalid replacement value (a {tn})")));
        }
        let v = tolstring(l, -1)?.unwrap();
        b.extend_from_slice((*v).as_bytes());
        pop(l, 1);
        Ok(())
    }
}

unsafe fn str_gsub(l: *mut State) -> VResult<i32> {
    unsafe {
        let src = arg_bytes(l, 1)?;
        let mut p = arg_bytes(l, 2)?;
        let tr = type_(l, 3);
        let max_s = optinteger(l, 4, src.len() as i32 + 1)?;
        let anchor = p.first() == Some(&b'^');
        if !(tr == T_NUMBER as i32
            || tr == T_STRING as i32
            || tr == T_FUNCTION as i32
            || tr == T_TABLE as i32)
        {
            return Err(typeerror(l, 3, "string/function/table"));
        }
        if anchor {
            p = &p[1..];
        }
        let mut ms = MatchState {
            matchdepth: LUAI_MAXCCALLS as i32,
            src,
            pat: p,
            l,
            level: 0,
            capture: [(0, 0); MAXCAPTURES],
        };
        let mut b = Vec::with_capacity(src.len());
        let mut s = 0usize;
        let mut copied = 0usize;
        let mut n = 0;
        let first = if anchor { None } else { ms.required_first() };
        let literal = !p.is_empty() && nospecials(p) && !p.contains(&b')');
        let replacement = (tr == T_STRING as i32)
            .then(|| (*(*index2addr(l, 3)).ts()).as_bytes())
            .filter(|r| !r.contains(&L_ESC));
        while n < max_s {
            ms.level = 0;
            if let Some(end) = first {
                s = ms.next_candidate(s, end);
                if s == src.len() {
                    break;
                }
            }
            let e = if literal {
                (src.len() - s >= p.len()
                    && crate::string::same_bytes(src.as_ptr().add(s), p.as_ptr(), p.len()))
                .then_some(s + p.len())
            } else {
                ms.do_match(s, 0)?
            };
            if let Some(e) = e {
                n += 1;
                crate::string::append(&mut b, &src[copied..s]);
                copied = e;
                match replacement {
                    Some(r) => crate::string::append(&mut b, r),
                    None => add_value(&ms, &mut b, s, e, tr)?,
                }
            }
            match e {
                Some(e) if e > s => s = e,
                _ if s < src.len() => s += 1,
                _ => break,
            }
            if anchor {
                break;
            }
        }
        crate::string::append(&mut b, &src[copied..]);
        pushlstring(l, &b)?;
        pushinteger(l, n);
        Ok(2)
    }
}

const FLAGS: &[u8] = b"-+ #0";

fn addquoted(b: &mut Vec<u8>, s: &[u8]) {
    b.push(b'"');
    for &c in s {
        match c {
            b'"' | b'\\' | b'\n' => {
                b.push(b'\\');
                b.push(c);
            }
            b'\r' => b.extend_from_slice(b"\\r"),
            0 => b.extend_from_slice(b"\\000"),
            _ => b.push(c),
        }
    }
    b.push(b'"');
}

struct FormatSpec {
    bytes: [u8; 32],
    len: usize,
}

impl FormatSpec {
    fn new() -> Self {
        let mut bytes = [0; 32];
        bytes[0] = b'%';
        FormatSpec { bytes, len: 1 }
    }

    fn extend_from_slice(&mut self, more: &[u8]) {
        self.bytes[self.len..self.len + more.len()].copy_from_slice(more);
        self.len += more.len();
    }

    fn push(&mut self, c: u8) {
        self.extend_from_slice(&[c]);
    }

    fn contains(&self, c: &u8) -> bool {
        self.bytes[..self.len].contains(c)
    }
}

#[cfg(not(target_family = "wasm"))]
fn cformat<T: CArg>(out: &mut Vec<u8>, form: &FormatSpec, arg: T) {
    let mut buf = std::mem::MaybeUninit::<[u8; 512]>::uninit();
    // SAFETY: `snprintf` only writes, and we only read what it says it wrote
    unsafe {
        let buf = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, 512);
        let n = arg.snprintf(buf, &form.bytes);
        out.extend_from_slice(&buf[..n.clamp(0, 511) as usize]);
    }
}

#[cfg(target_family = "wasm")]
fn cformat<T: CArg>(out: &mut Vec<u8>, form: &FormatSpec, arg: T) {
    crate::cstd::format(out, &form.bytes[..form.len], arg.arg());
}

fn push_fixed_float(out: &mut Vec<u8>, v: f64, prec: u32) -> bool {
    const POW10_F: [f64; 10] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9];
    const POW10_U: [u64; 10] = [
        1,
        10,
        100,
        1_000,
        10_000,
        100_000,
        1_000_000,
        10_000_000,
        100_000_000,
        1_000_000_000,
    ];
    if !v.is_finite() || prec > 9 {
        return false;
    }
    let scale_f = POW10_F[prec as usize];
    let scaled = v.abs() * scale_f;
    if scaled >= 4.5e15 {
        return false;
    }
    if (scaled.fract() - 0.5).abs() < 1e-6 {
        return false;
    }
    let rounded = (scaled + 0.5) as u64;
    let scale_u = POW10_U[prec as usize];
    let mut int_part = rounded / scale_u;
    let mut frac_part = rounded % scale_u;
    let mut buf = [0u8; 32];
    let mut at = buf.len();
    if prec > 0 {
        for _ in 0..prec {
            at -= 1;
            buf[at] = b'0' + (frac_part % 10) as u8;
            frac_part /= 10;
        }
        at -= 1;
        buf[at] = b'.';
    }
    loop {
        at -= 1;
        buf[at] = b'0' + (int_part % 10) as u8;
        int_part /= 10;
        if int_part == 0 {
            break;
        }
    }
    if v.is_sign_negative() {
        at -= 1;
        buf[at] = b'-';
    }
    crate::string::append(out, &buf[at..]);
    true
}

fn push_integer(out: &mut Vec<u8>, v: i64) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut rest = v.unsigned_abs();
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if v < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&digits[at..]);
}

#[cfg(not(target_family = "wasm"))]
use c_arguments::CArg;

#[cfg(not(target_family = "wasm"))]
mod c_arguments {
    pub(super) trait CArg {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32;
    }
    impl CArg for i32 {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32 {
            unsafe {
                libc::snprintf(
                    buf.as_mut_ptr() as *mut _,
                    buf.len(),
                    form.as_ptr() as *const _,
                    self,
                )
            }
        }
    }
    impl CArg for i64 {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32 {
            unsafe {
                libc::snprintf(
                    buf.as_mut_ptr() as *mut _,
                    buf.len(),
                    form.as_ptr() as *const _,
                    self as libc::c_longlong,
                )
            }
        }
    }
    impl CArg for u64 {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32 {
            unsafe {
                libc::snprintf(
                    buf.as_mut_ptr() as *mut _,
                    buf.len(),
                    form.as_ptr() as *const _,
                    self as libc::c_ulonglong,
                )
            }
        }
    }
    impl CArg for f64 {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32 {
            unsafe {
                libc::snprintf(
                    buf.as_mut_ptr() as *mut _,
                    buf.len(),
                    form.as_ptr() as *const _,
                    self,
                )
            }
        }
    }
    impl CArg for &std::ffi::CStr {
        fn snprintf(self, buf: &mut [u8], form: &[u8]) -> i32 {
            unsafe {
                libc::snprintf(
                    buf.as_mut_ptr() as *mut _,
                    buf.len(),
                    form.as_ptr() as *const _,
                    self.as_ptr(),
                )
            }
        }
    }
}

#[cfg(target_family = "wasm")]
trait CArg {
    fn arg(&self) -> crate::cstd::Arg<'_>;
}

#[cfg(target_family = "wasm")]
macro_rules! arguments {
    ($($from:ty => |$value:ident| $arg:expr),* $(,)?) => {
        $(impl CArg for $from {
            fn arg(&self) -> crate::cstd::Arg<'_> {
                let $value = self;
                $arg
            }
        })*
    };
}

#[cfg(target_family = "wasm")]
arguments!(
    i32 => |value| crate::cstd::Arg::Char(*value as u8),
    i64 => |value| crate::cstd::Arg::Signed(*value),
    u64 => |value| crate::cstd::Arg::Unsigned(*value),
    f64 => |value| crate::cstd::Arg::Float(*value),
    &std::ffi::CStr => |value| crate::cstd::Arg::Text(value.to_bytes()),
);

unsafe fn str_format(l: *mut State) -> VResult<i32> {
    unsafe {
        let top = gettop(l);
        let mut arg = 1;
        let fmt = arg_bytes(l, 1)?;
        let mut b = std::mem::take(&mut (*(*l).global).formatbuf);
        b.clear();
        let mut i = 0;
        while i < fmt.len() {
            if fmt[i] != L_ESC {
                let start = i;
                while i < fmt.len() && fmt[i] != L_ESC {
                    i += 1;
                }
                crate::string::append(&mut b, &fmt[start..i]);
                continue;
            }
            i += 1;
            if fmt.get(i) == Some(&L_ESC) {
                b.push(L_ESC);
                i += 1;
                continue;
            }
            if fmt.get(i) == Some(&b'*') {
                i += 1;
                arg += 1;
                if arg > top {
                    return Err(error_msg(l, &format!("missing argument #{arg}")));
                }
                let o = index2addr(l, arg);
                if (*o).tt == T_NUMBER && (*(*l).global).mt[T_NUMBER as usize].is_null() {
                    crate::num::num2str((*o).n(), &mut b);
                    continue;
                }
                let s = tolstring_meta(l, arg)?;
                crate::string::append(&mut b, (*s).as_bytes());
                pop(l, 1);
                continue;
            }
            arg += 1;
            if arg > top {
                return Err(error_msg(l, &format!("missing argument #{arg}")));
            }
            if fmt.get(i) == Some(&b's') {
                crate::string::append(&mut b, checklstring(l, arg)?);
                i += 1;
                continue;
            }
            let start = i;
            let at = |k: usize| fmt.get(k).copied().unwrap_or(0);
            let mut p = i;
            while at(p) != 0 && FLAGS.contains(&at(p)) {
                p += 1;
            }
            if p - start > FLAGS.len() {
                return Err(error_msg(l, "invalid format (repeated flags)"));
            }
            if at(p).is_ascii_digit() {
                p += 1;
            }
            if at(p).is_ascii_digit() {
                p += 1;
            }
            if at(p) == b'.' {
                p += 1;
                if at(p).is_ascii_digit() {
                    p += 1;
                }
                if at(p).is_ascii_digit() {
                    p += 1;
                }
            }
            if at(p).is_ascii_digit() {
                return Err(error_msg(l, "invalid format (width or precision too long)"));
            }
            let mut form = FormatSpec::new();
            form.extend_from_slice(&fmt[start..p.min(fmt.len())]);
            let indicator = at(p);
            i = p + 1;
            match indicator {
                b'c' => {
                    form.push(b'c');
                    let v = checknumber(l, arg)? as i32;
                    cformat(&mut b, &form, v);
                }
                b'd' | b'i' => {
                    let o = index2addr(l, arg);
                    let v: i64 = if (*o).tt == T_INTEGER {
                        (*o).l()
                    } else {
                        checknumber(l, arg)? as i64
                    };
                    if form.len == 1 {
                        push_integer(&mut b, v);
                        continue;
                    }
                    form.extend_from_slice(b"ll");
                    form.push(indicator);
                    cformat(&mut b, &form, v);
                }
                b'o' | b'u' | b'x' | b'X' => {
                    let o = index2addr(l, arg);
                    let v: u64 = if (*o).tt == T_INTEGER {
                        (*o).l() as u64
                    } else {
                        let a = checknumber(l, arg)?;
                        if a < 0.0 { (a as i64) as u64 } else { a as u64 }
                    };
                    form.extend_from_slice(b"ll");
                    form.push(indicator);
                    cformat(&mut b, &form, v);
                }
                b'e' | b'E' | b'f' | b'g' | b'G' => {
                    let v = checknumber(l, arg)?;
                    if indicator == b'f' {
                        let prec = if form.len == 1 {
                            Some(6)
                        } else if form.len == 2 && form.bytes[1] == b'.' {
                            Some(0)
                        } else if form.len == 3
                            && form.bytes[1] == b'.'
                            && form.bytes[2].is_ascii_digit()
                        {
                            Some((form.bytes[2] - b'0') as u32)
                        } else if form.len == 4
                            && form.bytes[1] == b'.'
                            && form.bytes[2] == b'0'
                            && form.bytes[3].is_ascii_digit()
                        {
                            Some((form.bytes[3] - b'0') as u32)
                        } else {
                            None
                        };
                        if let Some(prec) = prec
                            && push_fixed_float(&mut b, v, prec)
                        {
                            continue;
                        }
                    }
                    form.push(indicator);
                    cformat(&mut b, &form, v);
                }
                b'q' => {
                    let s = checklstring(l, arg)?;
                    addquoted(&mut b, s);
                }
                b's' => {
                    let s = checklstring(l, arg)?;
                    if form.len == 1 || (!form.contains(&b'.') && s.len() >= 100) {
                        crate::string::append(&mut b, s);
                    } else {
                        form.push(b's');
                        let mut z = s.to_vec();
                        z.push(0);
                        if let Ok(text) = std::ffi::CStr::from_bytes_until_nul(&z) {
                            cformat(&mut b, &form, text);
                        }
                    }
                }
                b'*' => return Err(error_msg(l, "'%*' does not take a form")),
                c => {
                    return Err(error_msg(
                        l,
                        &format!("invalid option '%{}' to 'format'", c as char),
                    ));
                }
            }
        }
        let pushed = pushlstring(l, &b);
        (*(*l).global).formatbuf = b;
        pushed?;
        Ok(1)
    }
}

unsafe fn str_split(l: *mut State) -> VResult<i32> {
    unsafe {
        let hay = arg_bytes(l, 1)?;
        let needle = optlstring(l, 2, b",")?.to_vec();
        let mut n = 0;
        if needle.is_empty() {
            createtable(l, hay.len() as i32, 0)?;
            for c in hay.chunks(1) {
                pushlstring(l, c)?;
                n += 1;
                rawseti(l, -2, n)?;
            }
            return Ok(1);
        }
        let mut span = 0;
        if needle.len() == 1 {
            let sep = needle[0];
            let count = hay.iter().filter(|&&c| c == sep).count() + 1;
            createtable(l, count as i32, 0)?;
            for (i, &c) in hay.iter().enumerate() {
                if c == sep {
                    pushlstring(l, &hay[span..i])?;
                    n += 1;
                    rawseti(l, -2, n)?;
                    span = i + 1;
                }
            }
        } else {
            createtable(l, 0, 0)?;
            if needle.len() <= hay.len() {
                let last = hay.len() - needle.len();
                let mut i = 0;
                let (first, wanted) = (needle[0], needle.len());
                while i <= last {
                    if *hay.get_unchecked(i) == first
                        && crate::string::same_bytes(hay.as_ptr().add(i), needle.as_ptr(), wanted)
                    {
                        pushlstring(l, &hay[span..i])?;
                        n += 1;
                        rawseti(l, -2, n)?;
                        span = i + needle.len();
                        i = span;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        pushlstring(l, &hay[span..])?;
        n += 1;
        rawseti(l, -2, n)?;
        Ok(1)
    }
}

const MAXINTSIZE: i32 = 16;
const SZINT: i32 = 8;
const MAXALIGN: i32 = 8;

#[derive(Clone, Copy, PartialEq)]
enum KOption {
    Int,
    Uint,
    Float,
    Char,
    String,
    Zstr,
    Padding,
    Paddalign,
    Nop,
}

struct Header {
    l: *mut State,
    islittle: bool,
    maxalign: i32,
}

impl Header {
    unsafe fn getnum(&self, fmt: &[u8], pos: &mut usize, df: i32) -> VResult<i32> {
        unsafe {
            if !fmt.get(*pos).is_some_and(|c| c.is_ascii_digit()) {
                return Ok(df);
            }
            let mut a: i32 = 0;
            loop {
                a = a * 10 + (fmt[*pos] - b'0') as i32;
                *pos += 1;
                if !(fmt.get(*pos).is_some_and(|c| c.is_ascii_digit()) && a <= (i32::MAX - 9) / 10)
                {
                    break;
                }
            }
            if a as usize > crate::string::MAXSSIZE
                || fmt.get(*pos).is_some_and(|c| c.is_ascii_digit())
            {
                return Err(error_msg(self.l, "size specifier is too large"));
            }
            Ok(a)
        }
    }

    unsafe fn getnumlimit(&self, fmt: &[u8], pos: &mut usize, df: i32) -> VResult<i32> {
        unsafe {
            let sz = self.getnum(fmt, pos, df)?;
            if sz > MAXINTSIZE || sz <= 0 {
                return Err(error_msg(
                    self.l,
                    &format!("integral size ({sz}) out of limits [1,{MAXINTSIZE}]"),
                ));
            }
            Ok(sz)
        }
    }

    unsafe fn getoption(
        &mut self,
        fmt: &[u8],
        pos: &mut usize,
        size: &mut i32,
    ) -> VResult<KOption> {
        unsafe {
            let opt = fmt[*pos];
            *pos += 1;
            *size = 0;
            Ok(match opt {
                b'b' => {
                    *size = 1;
                    KOption::Int
                }
                b'B' => {
                    *size = 1;
                    KOption::Uint
                }
                b'h' => {
                    *size = 2;
                    KOption::Int
                }
                b'H' => {
                    *size = 2;
                    KOption::Uint
                }
                b'l' => {
                    *size = 8;
                    KOption::Int
                }
                b'L' => {
                    *size = 8;
                    KOption::Uint
                }
                b'j' => {
                    *size = 4;
                    KOption::Int
                }
                b'J' | b'T' => {
                    *size = 4;
                    KOption::Uint
                }
                b'f' => {
                    *size = 4;
                    KOption::Float
                }
                b'd' | b'n' => {
                    *size = 8;
                    KOption::Float
                }
                b'i' => {
                    *size = self.getnumlimit(fmt, pos, 4)?;
                    KOption::Int
                }
                b'I' => {
                    *size = self.getnumlimit(fmt, pos, 4)?;
                    KOption::Uint
                }
                b's' => {
                    *size = self.getnumlimit(fmt, pos, 4)?;
                    KOption::String
                }
                b'c' => {
                    *size = self.getnum(fmt, pos, -1)?;
                    if *size == -1 {
                        return Err(error_msg(self.l, "missing size for format option 'c'"));
                    }
                    KOption::Char
                }
                b'z' => KOption::Zstr,
                b'x' => {
                    *size = 1;
                    KOption::Padding
                }
                b'X' => KOption::Paddalign,
                b' ' => KOption::Nop,
                b'<' => {
                    self.islittle = true;
                    KOption::Nop
                }
                b'>' => {
                    self.islittle = false;
                    KOption::Nop
                }
                b'=' => {
                    self.islittle = cfg!(target_endian = "little");
                    KOption::Nop
                }
                b'!' => {
                    self.maxalign = self.getnumlimit(fmt, pos, MAXALIGN)?;
                    KOption::Nop
                }
                c => {
                    return Err(error_msg(
                        self.l,
                        &format!("invalid format option '{}'", c as char),
                    ));
                }
            })
        }
    }

    unsafe fn getdetails(
        &mut self,
        totalsize: usize,
        fmt: &[u8],
        pos: &mut usize,
        psize: &mut i32,
    ) -> VResult<(KOption, i32)> {
        unsafe {
            let opt = self.getoption(fmt, pos, psize)?;
            let mut align = *psize;
            if opt == KOption::Paddalign
                && (*pos >= fmt.len()
                    || self.getoption(fmt, pos, &mut align)? == KOption::Char
                    || align == 0)
            {
                return Err(argerror(self.l, 1, "invalid next option for option 'X'"));
            }
            let ntoalign = if align <= 1 || opt == KOption::Char {
                0
            } else {
                if align > self.maxalign {
                    align = self.maxalign;
                }
                if align & (align - 1) != 0 {
                    return Err(argerror(
                        self.l,
                        1,
                        "format asks for alignment not power of 2",
                    ));
                }
                (align - (totalsize as i32 & (align - 1))) & (align - 1)
            };
            Ok((opt, ntoalign))
        }
    }
}

fn packint(b: &mut Vec<u8>, mut n: u64, islittle: bool, size: i32, neg: bool) {
    let size = size as usize;
    let mut buff = [0u8; MAXINTSIZE as usize];
    buff[if islittle { 0 } else { size - 1 }] = n as u8;
    for i in 1..size {
        n >>= 8;
        buff[if islittle { i } else { size - 1 - i }] = n as u8;
    }
    if neg && size > SZINT as usize {
        for i in SZINT as usize..size {
            buff[if islittle { i } else { size - 1 - i }] = 0xff;
        }
    }
    b.extend_from_slice(&buff[..size]);
}

fn copywithendian(src: &[u8], islittle: bool) -> Vec<u8> {
    if islittle == cfg!(target_endian = "little") {
        src.to_vec()
    } else {
        src.iter().rev().copied().collect()
    }
}

unsafe fn str_pack(l: *mut State) -> VResult<i32> {
    unsafe {
        let fmt = arg_bytes(l, 1)?;
        let fmt = &fmt[..fmt.iter().position(|&c| c == 0).unwrap_or(fmt.len())];
        let mut h = Header {
            l,
            islittle: cfg!(target_endian = "little"),
            maxalign: 1,
        };
        let mut arg = 1;
        let mut totalsize = 0usize;
        let mut b = Vec::new();
        let mut pos = 0;
        while pos < fmt.len() {
            let mut size = 0;
            let (opt, mut ntoalign) = h.getdetails(totalsize, fmt, &mut pos, &mut size)?;
            totalsize += (ntoalign + size) as usize;
            while ntoalign > 0 {
                b.push(0);
                ntoalign -= 1;
            }
            arg += 1;
            match opt {
                KOption::Int => {
                    let n = checknumber(l, arg)? as i64;
                    if size < SZINT {
                        let lim: i64 = 1 << (size * 8 - 1);
                        if !(-lim <= n && n < lim) {
                            return Err(argerror(l, arg, "integer overflow"));
                        }
                    }
                    packint(&mut b, n as u64, h.islittle, size, n < 0);
                }
                KOption::Uint => {
                    let n = checknumber(l, arg)? as i64;
                    if size < SZINT && (n as u64) >= (1u64 << (size * 8)) {
                        return Err(argerror(l, arg, "unsigned overflow"));
                    }
                    packint(&mut b, n as u64, h.islittle, size, false);
                }
                KOption::Float => {
                    let n = checknumber(l, arg)?;
                    let bytes = if size == 4 {
                        (n as f32).to_ne_bytes().to_vec()
                    } else {
                        n.to_ne_bytes().to_vec()
                    };
                    b.extend_from_slice(&copywithendian(&bytes, h.islittle));
                }
                KOption::Char => {
                    let s = checklstring(l, arg)?;
                    if s.len() > size as usize {
                        return Err(argerror(l, arg, "string longer than given size"));
                    }
                    b.extend_from_slice(s);
                    b.extend(std::iter::repeat_n(0, size as usize - s.len()));
                }
                KOption::String => {
                    let s = checklstring(l, arg)?;
                    if !(size >= 8 || (s.len() as u64) < (1u64 << (size * 8))) {
                        return Err(argerror(l, arg, "string length does not fit in given size"));
                    }
                    packint(&mut b, s.len() as u64, h.islittle, size, false);
                    b.extend_from_slice(s);
                    totalsize += s.len();
                }
                KOption::Zstr => {
                    let s = checklstring(l, arg)?;
                    if s.contains(&0) {
                        return Err(argerror(l, arg, "string contains zeros"));
                    }
                    b.extend_from_slice(s);
                    b.push(0);
                    totalsize += s.len() + 1;
                }
                KOption::Padding => {
                    b.push(0);
                    arg -= 1;
                }
                KOption::Paddalign | KOption::Nop => arg -= 1,
            }
        }
        pushlstring(l, &b)?;
        Ok(1)
    }
}

unsafe fn str_packsize(l: *mut State) -> VResult<i32> {
    unsafe {
        let fmt = arg_bytes(l, 1)?;
        let fmt = &fmt[..fmt.iter().position(|&c| c == 0).unwrap_or(fmt.len())];
        let mut h = Header {
            l,
            islittle: cfg!(target_endian = "little"),
            maxalign: 1,
        };
        let mut totalsize: i32 = 0;
        let mut pos = 0;
        while pos < fmt.len() {
            let mut size = 0;
            let (opt, ntoalign) = h.getdetails(totalsize as usize, fmt, &mut pos, &mut size)?;
            if opt == KOption::String || opt == KOption::Zstr {
                return Err(argerror(l, 1, "variable-length format"));
            }
            size += ntoalign;
            if totalsize as usize > crate::string::MAXSSIZE - size as usize {
                return Err(argerror(l, 1, "format result too large"));
            }
            totalsize += size;
        }
        pushinteger(l, totalsize);
        Ok(1)
    }
}

unsafe fn unpackint(
    l: *mut State,
    s: &[u8],
    islittle: bool,
    size: i32,
    issigned: bool,
) -> VResult<i64> {
    unsafe {
        let size_u = size as usize;
        let limit = size.min(SZINT) as usize;
        let mut res: u64 = 0;
        for i in (0..limit).rev() {
            res <<= 8;
            res |= s[if islittle { i } else { size_u - 1 - i }] as u64;
        }
        if size < SZINT {
            if issigned {
                let mask = 1u64 << (size * 8 - 1);
                res = (res ^ mask).wrapping_sub(mask);
            }
        } else if size > SZINT {
            let mask = if !issigned || (res as i64) >= 0 {
                0
            } else {
                0xff
            };
            for i in limit..size_u {
                if s[if islittle { i } else { size_u - 1 - i }] != mask {
                    return Err(error_msg(
                        l,
                        &format!("{size}-byte integer does not fit into Lua Integer"),
                    ));
                }
            }
        }
        Ok(res as i64)
    }
}

unsafe fn str_unpack(l: *mut State) -> VResult<i32> {
    unsafe {
        let fmt = arg_bytes(l, 1)?;
        let fmt = &fmt[..fmt.iter().position(|&c| c == 0).unwrap_or(fmt.len())];
        let data = arg_bytes(l, 2)?;
        let ld = data.len();
        let mut pos = (posrelat(optinteger(l, 3, 1)?, ld) - 1).max(0) as usize;
        let mut n = 0;
        if pos > ld {
            return Err(argerror(l, 3, "initial position out of string"));
        }
        let mut h = Header {
            l,
            islittle: cfg!(target_endian = "little"),
            maxalign: 1,
        };
        let mut fpos = 0;
        while fpos < fmt.len() {
            let mut size = 0;
            let (opt, ntoalign) = h.getdetails(pos, fmt, &mut fpos, &mut size)?;
            if ntoalign as usize + size as usize > ld - pos {
                return Err(argerror(l, 2, "data string too short"));
            }
            pos += ntoalign as usize;
            checkstack_msg(l, 2, "too many results")?;
            n += 1;
            match opt {
                KOption::Int => {
                    let r = unpackint(l, &data[pos..], h.islittle, size, true)?;
                    pushnumber(l, r as f64);
                }
                KOption::Uint => {
                    let r = unpackint(l, &data[pos..], h.islittle, size, false)? as u64;
                    pushnumber(l, r as f64);
                }
                KOption::Float => {
                    let bytes = copywithendian(&data[pos..pos + size as usize], h.islittle);
                    let num = if size == 4 {
                        f32::from_ne_bytes(bytes[..4].try_into().unwrap()) as f64
                    } else {
                        f64::from_ne_bytes(bytes[..8].try_into().unwrap())
                    };
                    pushnumber(l, num);
                }
                KOption::Char => pushlstring(l, &data[pos..pos + size as usize])?,
                KOption::String => {
                    let len = unpackint(l, &data[pos..], h.islittle, size, false)? as usize;
                    if len > ld - pos - size as usize {
                        return Err(argerror(l, 2, "data string too short"));
                    }
                    pushlstring(l, &data[pos + size as usize..pos + size as usize + len])?;
                    pos += len;
                }
                KOption::Zstr => {
                    let len = data[pos..].iter().position(|&c| c == 0).unwrap_or(ld - pos);
                    if pos + len >= ld {
                        return Err(argerror(l, 2, "unfinished string for format 'z'"));
                    }
                    pushlstring(l, &data[pos..pos + len])?;
                    pos += len + 1;
                }
                KOption::Paddalign | KOption::Padding | KOption::Nop => n -= 1,
            }
            pos += size as usize;
        }
        pushinteger(l, pos as i32 + 1);
        Ok(n + 1)
    }
}

pub unsafe fn open(l: *mut State) -> VResult<()> {
    unsafe {
        library(
            l,
            "string",
            &[
                ("byte", str_byte),
                ("char", str_char),
                ("find", str_find),
                ("format", str_format),
                ("gmatch", gmatch),
                ("gsub", str_gsub),
                ("len", str_len),
                ("lower", str_lower),
                ("match", str_match),
                ("rep", str_rep),
                ("reverse", str_reverse),
                ("sub", str_sub),
                ("upper", str_upper),
                ("split", str_split),
                ("pack", str_pack),
                ("packsize", str_packsize),
                ("unpack", str_unpack),
            ],
        )?;
        createtable(l, 0, 1)?;
        pushstring(l, "")?;
        pushvalue(l, -2);
        setmetatable(l, -2)?;
        pop(l, 1);
        pushvalue(l, -2);
        setfield(l, -2, "__index")?;
        pop(l, 2);
        Ok(())
    }
}
