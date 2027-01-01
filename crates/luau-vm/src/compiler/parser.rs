use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::ast::*;
use super::lexer::*;

#[derive(Clone, Debug)]
pub struct ParseError {
    pub location: Location,
    pub message: String,
}

type PResult<T> = Result<T, ParseError>;

const RECURSION_LIMIT: u32 = 1000;
const TYPE_LENGTH_LIMIT: usize = 1000;

struct FunctionState {
    vararg: bool,
    loop_depth: u32,
}

#[derive(Clone, Copy)]
struct Match {
    tok: Tok,
    position: Position,
}

const PIPE_PRIORITY: u32 = 4;

impl Match {
    fn of(l: &Lexeme) -> Match {
        Match {
            tok: l.tok,
            position: l.location.begin,
        }
    }
}

pub struct Parser<'a> {
    source: &'a [u8],
    lexer: Lexer<'a>,
    locals: Vec<Local>,
    local_map: HashMap<Name, LocalId>,
    local_stack: Vec<LocalId>,
    function_stack: Vec<FunctionState>,
    recursion: u32,
    end_mismatch_suspect: Option<Match>,
    type_function_depth: usize,
    declared_exports: HashSet<Name>,
    has_module_return: bool,
    has_exports: bool,
    next_function_id: u32,
    pub hotcomments: Vec<String>,
}

fn tok_describe(tok: Tok) -> String {
    Lexeme {
        tok,
        location: Location::default(),
        start: 0,
        len: 0,
        codepoint: 0,
        has_data: false,
    }
    .describe(b"")
}

fn hint_from_name(name: &str) -> TypeHint {
    match name {
        "nil" => TypeHint::Nil,
        "boolean" => TypeHint::Boolean,
        "number" => TypeHint::Number,
        "string" => TypeHint::String,
        "thread" => TypeHint::Thread,
        "buffer" => TypeHint::Buffer,
        "vector" => TypeHint::Vector,
        "integer" => TypeHint::Integer,
        _ => TypeHint::Any,
    }
}

impl<'a> Parser<'a> {
    pub fn new(source: &'a [u8]) -> Parser<'a> {
        let mut p = Parser {
            source,
            lexer: Lexer::new(source),
            locals: Vec::new(),
            local_map: HashMap::new(),
            local_stack: Vec::new(),
            function_stack: Vec::new(),
            recursion: 0,
            end_mismatch_suspect: None,
            type_function_depth: 0,
            declared_exports: HashSet::new(),
            has_module_return: false,
            has_exports: false,
            next_function_id: 0,
            hotcomments: Vec::new(),
        };
        p.lexer.set_skip_comments(true);
        p
    }

    fn cur(&self) -> Lexeme {
        self.lexer.lexeme
    }
    fn tok(&self) -> Tok {
        self.lexer.lexeme.tok
    }
    fn is_char(&self, c: u8) -> bool {
        self.tok() == Tok::Char(c)
    }
    fn is_kw(&self, kw: Kw) -> bool {
        self.tok() == Tok::Reserved(kw)
    }
    fn cur_name(&self) -> &'a [u8] {
        self.lexer.lexeme.data(self.source)
    }
    fn is_name(&self, word: &str) -> bool {
        self.tok() == Tok::Name && self.cur_name() == word.as_bytes()
    }

    fn next_lexeme(&mut self) -> PResult<()> {
        let mut tok = self.lexer.next_with(false, true).tok;
        while matches!(tok, Tok::BrokenComment | Tok::Comment | Tok::BlockComment) {
            let lexeme = self.lexer.lexeme;
            if tok == Tok::BrokenComment {
                return Ok(());
            }
            if tok == Tok::Comment && lexeme.len > 0 && self.source[lexeme.start as usize] == b'!' {
                let text = lexeme.data(self.source);
                let mut end = text.len();
                while end > 0 && is_space(text[end - 1]) {
                    end -= 1;
                }
                self.hotcomments
                    .push(String::from_utf8_lossy(&text[1..end]).into_owned());
            }
            tok = self.lexer.next_with(false, false).tok;
        }
        Ok(())
    }

    fn report<T>(&self, location: Location, message: String) -> PResult<T> {
        Err(ParseError { location, message })
    }

    fn describe_cur(&self) -> String {
        self.cur().describe(self.source)
    }

    fn inc_recursion(&mut self, context: &str) -> PResult<()> {
        self.recursion += 1;
        if self.recursion > RECURSION_LIMIT {
            return self.report(
                self.cur().location,
                format!("Exceeded allowed recursion depth; simplify your {context} to make the code compile"),
            );
        }
        Ok(())
    }

    fn expect_and_consume(&mut self, tok: Tok, context: Option<&str>) -> PResult<()> {
        if self.tok() != tok {
            let ts = tok_describe(tok);
            let cs = self.describe_cur();
            let loc = self.cur().location;
            return match context {
                Some(c) => self.report(loc, format!("Expected {ts} when parsing {c}, got {cs}")),
                None => self.report(loc, format!("Expected {ts}, got {cs}")),
            };
        }
        self.next_lexeme()
    }

    fn expect_char(&mut self, c: u8, context: &str) -> PResult<()> {
        self.expect_and_consume(Tok::Char(c), Some(context))
    }

    fn expect_match_fail(&self, tok: Tok, begin: Match, extra: &str) -> ParseError {
        let ts = tok_describe(tok);
        let ms = tok_describe(begin.tok);
        let cs = self.describe_cur();
        let message = if self.cur().location.begin.line == begin.position.line {
            format!(
                "Expected {ts} (to close {ms} at column {}), got {cs}{extra}",
                begin.position.column + 1
            )
        } else {
            format!(
                "Expected {ts} (to close {ms} at line {}), got {cs}{extra}",
                begin.position.line + 1
            )
        };
        ParseError {
            location: self.cur().location,
            message,
        }
    }

    fn expect_match_and_consume(&mut self, c: u8, begin: Match) -> PResult<()> {
        let tok = Tok::Char(c);
        if self.tok() != tok {
            return Err(self.expect_match_fail(tok, begin, ""));
        }
        self.next_lexeme()
    }

    fn expect_match_end_and_consume(&mut self, tok: Tok, begin: Match) -> PResult<()> {
        if self.tok() != tok {
            if let Some(suspect) = self.end_mismatch_suspect
                && suspect.position.line > begin.position.line
            {
                let ms = tok_describe(suspect.tok);
                let extra = format!(
                    "; did you forget to close {ms} at line {}?",
                    suspect.position.line + 1
                );
                return Err(self.expect_match_fail(tok, begin, &extra));
            }
            return Err(self.expect_match_fail(tok, begin, ""));
        }
        let cl = self.cur().location.begin;
        if cl.line != begin.position.line
            && cl.column != begin.position.column
            && self
                .end_mismatch_suspect
                .is_none_or(|s| s.position.line < begin.position.line)
        {
            self.end_mismatch_suspect = Some(begin);
        }
        self.next_lexeme()
    }

    fn intern(&self, s: &[u8]) -> Name {
        Rc::from(std::str::from_utf8(s).unwrap_or(""))
    }

    fn parse_name_opt(&mut self, context: Option<&str>) -> PResult<(Name, Location)> {
        if self.tok() != Tok::Name {
            let cs = self.describe_cur();
            let loc = self.cur().location;
            return match context {
                Some(c) => self.report(
                    loc,
                    format!("Expected identifier when parsing {c}, got {cs}"),
                ),
                None => self.report(loc, format!("Expected identifier, got {cs}")),
            };
        }
        let name = self.intern(self.cur_name());
        let loc = self.cur().location;
        self.next_lexeme()?;
        Ok((name, loc))
    }

    fn push_local(
        &mut self,
        name: Name,
        location: Location,
        is_const: bool,
        hint: (TypeHint, bool),
    ) -> LocalId {
        let shadow = self.local_map.get(&name).copied();
        let id = self.locals.len() as LocalId;
        self.locals.push(Local {
            name: name.clone(),
            location,
            shadow,
            function_depth: self.function_stack.len() as u32 - 1,
            loop_depth: self.function_stack.last().unwrap().loop_depth,
            is_const,
            is_exported: false,
            hint: hint.0,
            optional: hint.1,
        });
        self.local_map.insert(name, id);
        self.local_stack.push(id);
        id
    }

    fn save_locals(&self) -> usize {
        self.local_stack.len()
    }

    fn restore_locals(&mut self, offset: usize) {
        while self.local_stack.len() > offset {
            let id = self.local_stack.pop().unwrap();
            let l = &self.locals[id as usize];
            match l.shadow {
                Some(s) => {
                    self.local_map.insert(l.name.clone(), s);
                }
                None => {
                    self.local_map.remove(&l.name);
                }
            }
        }
    }

    pub fn parse_chunk(mut self) -> PResult<Chunk> {
        self.next_lexeme()?;
        self.function_stack.push(FunctionState {
            vararg: true,
            loop_depth: 0,
        });
        let body = self.parse_block()?;
        if self.tok() != Tok::Eof {
            self.expect_and_consume(Tok::Eof, None)?;
        }
        let lines = self.cur().location.end.line
            + (!self.source.is_empty() && *self.source.last().unwrap() != b'\n') as u32;
        let mut native_module = false;
        let mut optimize = None;
        for hc in &self.hotcomments {
            let hc = hc.trim();
            if hc == "native" {
                native_module = true;
            } else if let Some(level) = hc.strip_prefix("optimize ") {
                optimize = level.trim().parse::<u8>().ok().map(|l| l.min(2));
            }
        }
        let main = Rc::new(Function {
            location: body.location,
            attrs: FunctionAttrs::default(),
            self_local: None,
            args: Vec::new(),
            vararg: true,
            body,
            function_depth: 0,
            debugname: None,
            return_hint: TypeHint::Any,
            id: self.next_function_id,
        });
        Ok(Chunk {
            main,
            locals: self.locals,
            has_exports: self.has_exports,
            lines,
            native_module,
            optimize_hot_comment: optimize,
        })
    }

    fn block_follow(&self) -> bool {
        matches!(
            self.tok(),
            Tok::Eof
                | Tok::Reserved(Kw::Else)
                | Tok::Reserved(Kw::Elseif)
                | Tok::Reserved(Kw::End)
                | Tok::Reserved(Kw::Until)
        )
    }

    fn parse_block(&mut self) -> PResult<Block> {
        let begin = self.save_locals();
        let block = self.parse_block_no_scope()?;
        self.restore_locals(begin);
        Ok(block)
    }

    fn parse_block_no_scope(&mut self) -> PResult<Block> {
        let prev = self.lexer.prev_location.end;
        let mut body = Vec::new();
        while !self.block_follow() {
            let old = self.recursion;
            self.inc_recursion("block")?;
            let stat = self.parse_stat()?;
            self.recursion = old;
            if self.is_char(b';') {
                self.next_lexeme()?;
            }
            let last = matches!(
                stat.kind,
                StatKind::Break | StatKind::Continue | StatKind::Return(_)
            );
            body.push(stat);
            if last {
                break;
            }
        }
        Ok(Block {
            location: Location::new(prev, self.cur().location.begin),
            body,
        })
    }

    fn parse_stat(&mut self) -> PResult<Stat> {
        match self.tok() {
            Tok::Reserved(Kw::If) => return self.parse_if(),
            Tok::Reserved(Kw::While) => return self.parse_while(),
            Tok::Reserved(Kw::Do) => return self.parse_do(),
            Tok::Reserved(Kw::For) => return self.parse_for(),
            Tok::Reserved(Kw::Repeat) => return self.parse_repeat(),
            Tok::Reserved(Kw::Function) => {
                return self.parse_function_stat(FunctionAttrs::default(), None);
            }
            Tok::Reserved(Kw::Local) => {
                let start = self.cur().location;
                return self.parse_local(start, FunctionAttrs::default(), false, false);
            }
            Tok::Reserved(Kw::Return) => return self.parse_return(),
            Tok::Reserved(Kw::Break) => return self.parse_break(),
            Tok::Attribute | Tok::AttributeOpen => return self.parse_attribute_stat(),
            _ => {}
        }
        if self.at_try() {
            let expr = self.parse_expr(0)?;
            return Ok(Stat {
                location: expr.location,
                kind: StatKind::Expr(expr),
            });
        }
        let start = self.cur().location;
        let mut expr = self.parse_primary_expr(true)?;
        while self.at_pipe() {
            self.next_lexeme()?;
            self.next_lexeme()?;
            let stage = self.parse_expr(PIPE_PRIORITY)?;
            expr = self.pipe_stage(expr, stage)?;
        }
        if matches!(expr.kind, ExprKind::Call { .. }) {
            return Ok(Stat {
                location: expr.location,
                kind: StatKind::Expr(expr),
            });
        }
        if self.is_char(b',') || self.is_char(b'=') {
            return self.parse_assignment(expr);
        }
        if let Some(op) = self.compound_op() {
            return self.parse_compound_assignment(expr, op);
        }
        let ident: Option<Name> = match &expr.kind {
            ExprKind::Global(name) => Some(name.clone()),
            ExprKind::Local { local, .. } => Some(self.locals[*local as usize].name.clone()),
            _ => None,
        };
        let ident = ident.as_deref();
        if ident == Some("type") {
            return self.parse_type_alias(expr.location, false);
        }
        if ident == Some("opaque") && self.is_name("type") {
            self.next_lexeme()?;
            return self.parse_type_alias(expr.location, false);
        }
        if ident == Some("export") {
            let cur = self.tok();
            let is_export_value = cur == Tok::Reserved(Kw::Local)
                || cur == Tok::Reserved(Kw::Function)
                || self.is_name("const");
            if is_export_value {
                return self.parse_export_value(expr.location, FunctionAttrs::default());
            } else if self.is_name("type") {
                self.next_lexeme()?;
                return self.parse_type_alias(expr.location, true);
            } else if self.is_name("opaque") && self.lexer.lookahead().tok == Tok::Name {
                self.next_lexeme()?;
                if !self.is_name("type") {
                    return self.report(
                        self.cur().location,
                        "Expected 'type' after 'export opaque'".into(),
                    );
                }
                self.next_lexeme()?;
                return self.parse_type_alias(expr.location, true);
            }
        }
        if ident == Some("continue") {
            return self.parse_continue(expr.location);
        }
        if ident == Some("const") {
            return self.parse_local(expr.location, FunctionAttrs::default(), true, false);
        }
        let _ = start;
        self.report(
            expr.location,
            "Incomplete statement: expected assignment or a function call".into(),
        )
    }

    fn parse_if(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        self.next_lexeme()?;
        let mut cond_local = None;
        let cond;
        if self.is_kw(Kw::Local)
            || (self.is_name("const") && self.lexer.lookahead().tok == Tok::Name)
        {
            let is_const = self.is_name("const");
            self.next_lexeme()?;
            let (name, loc, hint) = self.parse_binding()?;
            if self.is_char(b',') {
                return self.report(
                    self.cur().location,
                    "Expected '=' after variable name in 'if local', got ','; only a single binding is allowed".into(),
                );
            }
            self.expect_char(b'=', "if local declaration")?;
            cond = self.parse_expr(0)?;
            let begin = self.save_locals();
            cond_local = Some(self.push_local(name, loc, is_const, hint));
            let match_then = Match::of(&self.cur());
            self.expect_and_consume(Tok::Reserved(Kw::Then), Some("if statement"))?;
            let then_body = self.parse_block()?;
            self.restore_locals(begin);
            let (else_body, end) = self.parse_else_body(start, match_then)?;
            return Ok(Stat {
                location: Location::new(start.begin, end.end),
                kind: StatKind::If {
                    cond,
                    then_body,
                    else_body,
                    cond_local,
                },
            });
        }
        cond = self.parse_expr(0)?;
        let match_then = Match::of(&self.cur());
        self.expect_and_consume(Tok::Reserved(Kw::Then), Some("if statement"))?;
        let then_body = self.parse_block()?;
        let (else_body, end) = self.parse_else_body(start, match_then)?;
        Ok(Stat {
            location: Location::new(start.begin, end.end),
            kind: StatKind::If {
                cond,
                then_body,
                else_body,
                cond_local,
            },
        })
    }

    fn parse_else_body(
        &mut self,
        start: Location,
        match_then: Match,
    ) -> PResult<(Option<Box<Stat>>, Location)> {
        if self.is_kw(Kw::Elseif) {
            let old = self.recursion;
            self.inc_recursion("elseif")?;
            let elsebody = self.parse_if()?;
            self.recursion = old;
            let end = elsebody.location;
            return Ok((Some(Box::new(elsebody)), end));
        }
        let mut match_else = match_then;
        let mut else_body = None;
        if self.is_kw(Kw::Else) {
            match_else = Match::of(&self.cur());
            self.next_lexeme()?;
            let block = self.parse_block()?;
            else_body = Some(Box::new(Stat {
                location: block.location,
                kind: StatKind::Block(block),
            }));
        }
        let end = self.cur().location;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_else)?;
        let _ = start;
        Ok((else_body, end))
    }

    fn parse_while(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        self.next_lexeme()?;
        let cond = self.parse_expr(0)?;
        let match_do = Match::of(&self.cur());
        self.expect_and_consume(Tok::Reserved(Kw::Do), Some("while loop"))?;
        self.function_stack.last_mut().unwrap().loop_depth += 1;
        let body = self.parse_block()?;
        self.function_stack.last_mut().unwrap().loop_depth -= 1;
        let end = self.cur().location;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_do)?;
        Ok(Stat {
            location: Location::new(start.begin, end.end),
            kind: StatKind::While {
                cond,
                body,
                cond_local: None,
            },
        })
    }

    fn parse_repeat(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        let match_repeat = Match::of(&self.cur());
        self.next_lexeme()?;
        let begin = self.save_locals();
        self.function_stack.last_mut().unwrap().loop_depth += 1;
        let body = self.parse_block_no_scope()?;
        self.function_stack.last_mut().unwrap().loop_depth -= 1;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::Until), match_repeat)?;
        let cond = self.parse_expr(0)?;
        self.restore_locals(begin);
        Ok(Stat {
            location: Location::new(start.begin, cond.location.end),
            kind: StatKind::Repeat { body, cond },
        })
    }

    fn parse_do(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        let match_do = Match::of(&self.cur());
        self.next_lexeme()?;
        let mut body = self.parse_block()?;
        body.location.begin = start.begin;
        let end = self.cur().location;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_do)?;
        body.location.end = end.end;
        Ok(Stat {
            location: body.location,
            kind: StatKind::Block(body),
        })
    }

    fn parse_break(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        self.next_lexeme()?;
        if self.function_stack.last().unwrap().loop_depth == 0 {
            return self.report(start, "break statement must be inside a loop".into());
        }
        Ok(Stat {
            location: start,
            kind: StatKind::Break,
        })
    }

    fn parse_continue(&mut self, start: Location) -> PResult<Stat> {
        if self.function_stack.last().unwrap().loop_depth == 0 {
            return self.report(start, "continue statement must be inside a loop".into());
        }
        Ok(Stat {
            location: start,
            kind: StatKind::Continue,
        })
    }

    fn parse_for(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        self.next_lexeme()?;
        let (name, loc, hint) = self.parse_binding()?;
        if self.is_char(b'=') {
            self.next_lexeme()?;
            let from = self.parse_expr(0)?;
            self.expect_char(b',', "index range")?;
            let to = self.parse_expr(0)?;
            let mut step = None;
            if self.is_char(b',') {
                self.next_lexeme()?;
                step = Some(self.parse_expr(0)?);
            }
            let match_do = Match::of(&self.cur());
            self.expect_and_consume(Tok::Reserved(Kw::Do), Some("for loop"))?;
            let begin = self.save_locals();
            self.function_stack.last_mut().unwrap().loop_depth += 1;
            let var = self.push_local(name, loc, false, hint);
            let body = self.parse_block()?;
            self.function_stack.last_mut().unwrap().loop_depth -= 1;
            self.restore_locals(begin);
            let end = self.cur().location;
            self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_do)?;
            return Ok(Stat {
                location: Location::new(start.begin, end.end),
                kind: StatKind::For {
                    var,
                    from,
                    to,
                    step,
                    body,
                },
            });
        }
        let mut names = vec![(name, loc, hint)];
        if self.is_char(b',') {
            self.next_lexeme()?;
            self.parse_binding_list(&mut names, false)?;
        }
        self.expect_and_consume(Tok::Reserved(Kw::In), Some("for loop"))?;
        let values = self.parse_expr_list()?;
        let match_do = Match::of(&self.cur());
        self.expect_and_consume(Tok::Reserved(Kw::Do), Some("for loop"))?;
        let begin = self.save_locals();
        self.function_stack.last_mut().unwrap().loop_depth += 1;
        let vars: Vec<LocalId> = names
            .into_iter()
            .map(|(n, l, h)| self.push_local(n, l, false, h))
            .collect();
        let body = self.parse_block()?;
        self.function_stack.last_mut().unwrap().loop_depth -= 1;
        self.restore_locals(begin);
        let end = self.cur().location;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_do)?;
        Ok(Stat {
            location: Location::new(start.begin, end.end),
            kind: StatKind::ForIn { vars, values, body },
        })
    }

    fn parse_function_name(&mut self) -> PResult<(Expr, bool, Option<Name>)> {
        let mut debugname = if self.tok() == Tok::Name {
            Some(self.intern(self.cur_name()))
        } else {
            None
        };
        let mut expr = self.parse_name_expr(Some("function name"))?;
        let old = self.recursion;
        let mut hasself = false;
        while self.is_char(b'.') {
            let op = self.cur().location.begin;
            self.next_lexeme()?;
            let (name, nloc) = self.parse_name_opt(Some("field name"))?;
            debugname = Some(name.clone());
            expr = Expr {
                location: Location::new(expr.location.begin, nloc.end),
                kind: ExprKind::IndexName {
                    expr: Box::new(expr),
                    index: name,
                    index_location: nloc,
                    op: b'.',
                },
            };
            let _ = op;
            self.inc_recursion("function name")?;
        }
        self.recursion = old;
        if self.is_char(b':') {
            self.next_lexeme()?;
            let (name, nloc) = self.parse_name_opt(Some("method name"))?;
            debugname = Some(name.clone());
            expr = Expr {
                location: Location::new(expr.location.begin, nloc.end),
                kind: ExprKind::IndexName {
                    expr: Box::new(expr),
                    index: name,
                    index_location: nloc,
                    op: b':',
                },
            };
            hasself = true;
        }
        Ok((expr, hasself, debugname))
    }

    fn is_lvalue(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Local { local, .. } => !self.locals[*local as usize].is_const,
            ExprKind::Global(_) | ExprKind::IndexExpr { .. } | ExprKind::IndexName { .. } => true,
            _ => false,
        }
    }

    fn lvalue_error<T>(&self, expr: &Expr) -> PResult<T> {
        if let ExprKind::Local { local, .. } = &expr.kind
            && self.locals[*local as usize].is_const
        {
            let name = self.locals[*local as usize].name.clone();
            return self.report(
                expr.location,
                format!("Variable '{name}' is constant and may not be reassigned"),
            );
        }
        self.report(
            expr.location,
            "Assigned expression must be a variable or a field".into(),
        )
    }

    fn parse_function_stat(
        &mut self,
        attrs: FunctionAttrs,
        attr_start: Option<Location>,
    ) -> PResult<Stat> {
        let start = attr_start.unwrap_or(self.cur().location);
        let match_function = Match::of(&self.cur());
        self.next_lexeme()?;
        let (name, hasself, debugname) = self.parse_function_name()?;
        if !self.is_lvalue(&name) {
            return self.lvalue_error(&name);
        }
        let (func, _) =
            self.parse_function_body(hasself, match_function, debugname, None, attrs, false)?;
        Ok(Stat {
            location: Location::new(start.begin, func.location.end),
            kind: StatKind::Function { name, func },
        })
    }

    fn parse_attributes(&mut self) -> PResult<(FunctionAttrs, Location)> {
        let start = self.cur().location;
        let mut attrs = FunctionAttrs::default();
        let mut seen: Vec<String> = Vec::new();
        while matches!(self.tok(), Tok::Attribute | Tok::AttributeOpen) {
            if self.tok() == Tok::Attribute {
                let loc = self.cur().location;
                let name = String::from_utf8_lossy(self.cur_name()).into_owned();
                self.validate_attribute(loc, &name, &mut attrs, &mut seen)?;
                self.next_lexeme()?;
            } else {
                let open = Match::of(&self.cur());
                let open_loc = self.cur().location;
                self.next_lexeme()?;
                if self.is_char(b']') {
                    return self.report(
                        Location::new(open_loc.begin, self.cur().location.end),
                        "Attribute list cannot be empty".into(),
                    );
                }
                loop {
                    let (name, nloc) = self.parse_name_opt(Some("attribute name"))?;
                    let t = self.tok();
                    if matches!(
                        t,
                        Tok::RawString | Tok::QuotedString | Tok::Char(b'{') | Tok::Char(b'(')
                    ) {
                        let (args, args_loc) = self.parse_call_list()?;
                        for arg in &args {
                            let literal = matches!(
                                arg.kind,
                                ExprKind::Nil
                                    | ExprKind::Bool(_)
                                    | ExprKind::Number(_)
                                    | ExprKind::String(_)
                                    | ExprKind::Table(_)
                            );
                            if !literal {
                                return self.report(
                                    args_loc,
                                    "Only literals can be passed as arguments for attributes"
                                        .into(),
                                );
                            }
                        }
                    }
                    self.validate_attribute(nloc, &name, &mut attrs, &mut seen)?;
                    if self.is_char(b',') {
                        self.next_lexeme()?;
                    } else {
                        break;
                    }
                }
                self.expect_match_and_consume(b']', open)?;
            }
        }
        Ok((attrs, start))
    }

    fn validate_attribute(
        &self,
        loc: Location,
        name: &str,
        attrs: &mut FunctionAttrs,
        seen: &mut Vec<String>,
    ) -> PResult<()> {
        match name {
            "checked" => attrs.checked = true,
            "native" => attrs.native = true,
            "deprecated" => attrs.deprecated = true,
            "" => return self.report(loc, "Attribute name is missing".into()),
            _ => return self.report(loc, format!("Invalid attribute '@{name}'")),
        }
        if seen.iter().any(|s| s == name) {
            return self.report(loc, format!("Cannot duplicate attribute '@{name}'"));
        }
        seen.push(name.to_owned());
        Ok(())
    }

    fn parse_attribute_stat(&mut self) -> PResult<Stat> {
        let (attrs, start) = self.parse_attributes()?;
        match self.tok() {
            Tok::Reserved(Kw::Function) => self.parse_function_stat(attrs, Some(start)),
            Tok::Reserved(Kw::Local) => self.parse_local(start, attrs, false, true),
            Tok::Name if self.is_name("export") => {
                self.next_lexeme()?;
                self.parse_export_value(start, attrs)
            }
            Tok::Name if self.is_name("const") => {
                self.next_lexeme()?;
                self.parse_local_after_keyword(start, attrs, true, true)
            }
            _ => self.report(
                self.cur().location,
                format!(
                    "Expected 'function', 'local function', 'const function', 'declare function' or a function type declaration after attribute, but got {} instead",
                    self.describe_cur()
                ),
            ),
        }
    }

    fn parse_local(
        &mut self,
        start: Location,
        attrs: FunctionAttrs,
        is_const: bool,
        has_attrs: bool,
    ) -> PResult<Stat> {
        if !is_const {
            self.next_lexeme()?;
        }
        self.parse_local_after_keyword(start, attrs, is_const, has_attrs)
    }

    fn parse_local_after_keyword(
        &mut self,
        start: Location,
        attrs: FunctionAttrs,
        is_const: bool,
        has_attrs: bool,
    ) -> PResult<Stat> {
        if self.is_kw(Kw::Function) {
            let mut match_function = Match::of(&self.cur());
            self.next_lexeme()?;
            if match_function.position.line == start.begin.line {
                match_function.position.column = start.begin.column;
            }
            let (name, nloc) = self.parse_name_opt(Some("variable name"))?;
            let (func, var) = self.parse_function_body(
                false,
                match_function,
                Some(name.clone()),
                Some((name, nloc)),
                attrs,
                is_const,
            )?;
            return Ok(Stat {
                location: Location::new(start.begin, func.location.end),
                kind: StatKind::LocalFunction {
                    var: var.unwrap(),
                    func,
                    is_const,
                },
            });
        }
        if has_attrs {
            return self.report(
                self.cur().location,
                format!("Expected 'function' after local declaration with attribute, but got {} instead", self.describe_cur()),
            );
        }
        let mut names = Vec::new();
        self.parse_binding_list_const(&mut names, is_const)?;
        let mut values = Vec::new();
        if self.is_char(b'=') {
            self.next_lexeme()?;
            values = self.parse_expr_list()?;
        }
        let vars: Vec<LocalId> = names
            .into_iter()
            .map(|(n, l, h)| self.push_local(n, l, is_const, h))
            .collect();
        let end = values
            .last()
            .map(|v| v.location)
            .unwrap_or(self.lexer.prev_location);
        let location = Location::new(start.begin, end.end);
        if is_const {
            let enough = values
                .last()
                .is_some_and(|v| matches!(v.kind, ExprKind::Call { .. } | ExprKind::Varargs))
                || values.len() == vars.len();
            if !enough {
                return self.report(location, "Missing initializer in const declaration".into());
            }
        }
        Ok(Stat {
            location,
            kind: StatKind::Local {
                vars,
                values,
                is_const,
                is_exported: false,
            },
        })
    }

    fn parse_export_value(&mut self, start: Location, attrs: FunctionAttrs) -> PResult<Stat> {
        if self.function_stack.len() != 1 || self.recursion != 1 {
            return self.report(
                start,
                "'export' may only be applied to top-level statements".into(),
            );
        }
        if self.has_module_return {
            return self.report(
                start,
                "Exporting values is not compatible with top-level return (export/return conflict)"
                    .into(),
            );
        }
        let has_attrs = attrs.native || attrs.checked || attrs.deprecated;
        if has_attrs && !self.is_kw(Kw::Function) {
            return self.report(
                self.cur().location,
                format!("Expected 'function' after export declaration with attribute, but got {} instead", self.describe_cur()),
            );
        }
        self.has_exports = true;
        let mut stat;
        if self.is_kw(Kw::Local) {
            if self.lexer.lookahead().tok == Tok::Reserved(Kw::Function) {
                return self.report(start, "'export' must be followed by an identifier or 'function'; try removing 'local'".into());
            }
            stat = self.parse_local(start, FunctionAttrs::default(), false, false)?;
        } else if self.is_kw(Kw::Function) {
            stat = self.parse_local_after_keyword(start, attrs, true, has_attrs)?;
            if let StatKind::LocalFunction { var, .. } = &stat.kind {
                let var = *var;
                self.mark_export(var)?;
            }
            return Ok(stat);
        } else if self.is_name("const") {
            self.next_lexeme()?;
            if self.is_kw(Kw::Function) {
                return self.report(
                    start,
                    "'export' must be followed by an identifier or 'function'".into(),
                );
            }
            stat = self.parse_local_after_keyword(start, FunctionAttrs::default(), true, false)?;
        } else {
            return self.report(
                start,
                "'export' must be followed by an identifier or 'function'".into(),
            );
        }
        if let StatKind::Local {
            vars, is_exported, ..
        } = &mut stat.kind
        {
            *is_exported = true;
            let vars = vars.clone();
            for v in vars {
                self.mark_export(v)?;
            }
        }
        Ok(stat)
    }

    fn mark_export(&mut self, var: LocalId) -> PResult<()> {
        let name = self.locals[var as usize].name.clone();
        let loc = self.locals[var as usize].location;
        if !self.declared_exports.insert(name.clone()) {
            return self.report(loc, format!("Duplicate exported identifier '{name}'"));
        }
        self.locals[var as usize].is_exported = true;
        Ok(())
    }

    fn parse_return(&mut self) -> PResult<Stat> {
        let start = self.cur().location;
        self.next_lexeme()?;
        let mut list = Vec::new();
        if !self.block_follow() && !self.is_char(b';') {
            list = self.parse_expr_list()?;
        }
        let end = list.last().map(|e| e.location).unwrap_or(start);
        let location = Location::new(start.begin, end.end);
        if self.function_stack.len() == 1 {
            if !self.declared_exports.is_empty() {
                return self.report(location, "Exporting values is not compatible with top-level return (export/return conflict)".into());
            }
            self.has_module_return = true;
        }
        Ok(Stat {
            location,
            kind: StatKind::Return(list),
        })
    }

    fn parse_type_alias(&mut self, start: Location, exported: bool) -> PResult<Stat> {
        if self.is_kw(Kw::Function) {
            return self.parse_type_function(start);
        }
        self.parse_name_opt(Some("type name"))?;
        self.parse_generic_type_list(true)?;
        self.expect_char(b'=', "type alias")?;
        let ty = self.parse_type()?;
        let _ = ty;
        Ok(Stat {
            location: Location::new(start.begin, self.lexer.prev_location.end),
            kind: StatKind::TypeOnly { exported },
        })
    }

    fn parse_type_function(&mut self, start: Location) -> PResult<Stat> {
        let match_fn = Match::of(&self.cur());
        self.next_lexeme()?;
        let (name, _) = self.parse_name_opt(Some("type function name"))?;
        let old_depth = self.type_function_depth;
        self.type_function_depth = self.function_stack.len();
        let (func, _) = self.parse_function_body(
            false,
            match_fn,
            Some(name),
            None,
            FunctionAttrs::default(),
            false,
        )?;
        self.type_function_depth = old_depth;
        Ok(Stat {
            location: Location::new(start.begin, func.location.end),
            kind: StatKind::TypeOnly { exported: false },
        })
    }

    fn parse_assignment(&mut self, initial: Expr) -> PResult<Stat> {
        if !self.is_lvalue(&initial) {
            return self.lvalue_error(&initial);
        }
        let mut vars = vec![initial];
        while self.is_char(b',') {
            self.next_lexeme()?;
            let expr = self.parse_primary_expr(true)?;
            if !self.is_lvalue(&expr) {
                return self.lvalue_error(&expr);
            }
            vars.push(expr);
        }
        self.expect_char(b'=', "assignment")?;
        let values = self.parse_expr_list()?;
        let location = Location::new(vars[0].location.begin, values.last().unwrap().location.end);
        Ok(Stat {
            location,
            kind: StatKind::Assign { vars, values },
        })
    }

    fn compound_op(&self) -> Option<BinaryOp> {
        Some(match self.tok() {
            Tok::AddAssign => BinaryOp::Add,
            Tok::SubAssign => BinaryOp::Sub,
            Tok::MulAssign => BinaryOp::Mul,
            Tok::DivAssign => BinaryOp::Div,
            Tok::FloorDivAssign => BinaryOp::FloorDiv,
            Tok::ModAssign => BinaryOp::Mod,
            Tok::PowAssign => BinaryOp::Pow,
            Tok::ConcatAssign => BinaryOp::Concat,
            _ => return None,
        })
    }

    fn parse_compound_assignment(&mut self, initial: Expr, op: BinaryOp) -> PResult<Stat> {
        if !self.is_lvalue(&initial) {
            return self.lvalue_error(&initial);
        }
        self.next_lexeme()?;
        let value = self.parse_expr(0)?;
        let location = Location::new(initial.location.begin, value.location.end);
        Ok(Stat {
            location,
            kind: StatKind::CompoundAssign {
                op,
                var: initial,
                value,
            },
        })
    }

    fn parse_function_body(
        &mut self,
        hasself: bool,
        match_function: Match,
        debugname: Option<Name>,
        local_name: Option<(Name, Location)>,
        attrs: FunctionAttrs,
        is_const: bool,
    ) -> PResult<(Rc<Function>, Option<LocalId>)> {
        let start = match_function.position;
        self.parse_generic_type_list(false)?;
        let match_paren = Match::of(&self.cur());
        self.expect_char(b'(', "function")?;
        let mut args = Vec::new();
        let mut vararg = false;
        if !self.is_char(b')') {
            vararg = self.parse_binding_list(&mut args, true)?;
        }
        self.expect_match_and_consume(b')', match_paren)?;
        let return_hint = self.parse_optional_return_type()?;
        let fun_local =
            local_name.map(|(n, l)| self.push_local(n, l, is_const, (TypeHint::Function, false)));
        let begin = self.save_locals();
        self.function_stack.push(FunctionState {
            vararg,
            loop_depth: 0,
        });
        let self_local = if hasself {
            let loc = Location {
                begin: start,
                end: start,
            };
            Some(self.push_local(Rc::from("self"), loc, false, (TypeHint::Any, false)))
        } else {
            None
        };
        let arg_ids: Vec<LocalId> = args
            .into_iter()
            .map(|(n, l, h)| self.push_local(n, l, false, h))
            .collect();
        let body = self.parse_block()?;
        self.function_stack.pop();
        self.restore_locals(begin);
        let end = self.cur().location;
        self.expect_match_end_and_consume(Tok::Reserved(Kw::End), match_function)?;
        self.next_function_id += 1;
        let func = Function {
            location: Location::new(start, end.end),
            attrs,
            self_local,
            args: arg_ids,
            vararg,
            body,
            function_depth: self.function_stack.len() as u32,
            debugname,
            return_hint,
            id: self.next_function_id,
        };
        Ok((Rc::new(func), fun_local))
    }

    fn parse_expr_list(&mut self) -> PResult<Vec<Expr>> {
        let mut result = vec![self.parse_expr(0)?];
        while self.is_char(b',') {
            self.next_lexeme()?;
            if self.is_char(b')') {
                return self.report(
                    self.cur().location,
                    "Expected expression after ',' but got ')' instead".into(),
                );
            }
            result.push(self.parse_expr(0)?);
        }
        Ok(result)
    }

    fn parse_binding(&mut self) -> PResult<(Name, Location, (TypeHint, bool))> {
        let (name, loc) = self.parse_name_opt(Some("variable name"))?;
        let hint = self.parse_optional_type()?;
        Ok((name, loc, hint))
    }

    fn parse_binding_list(
        &mut self,
        result: &mut Vec<(Name, Location, (TypeHint, bool))>,
        allow_dot3: bool,
    ) -> PResult<bool> {
        loop {
            if self.tok() == Tok::Dot3 && allow_dot3 {
                self.next_lexeme()?;
                if self.is_char(b':') {
                    self.next_lexeme()?;
                    self.parse_variadic_argument_type_pack()?;
                }
                return Ok(true);
            }
            result.push(self.parse_binding()?);
            if !self.is_char(b',') {
                break;
            }
            self.next_lexeme()?;
        }
        Ok(false)
    }

    fn parse_binding_list_const(
        &mut self,
        result: &mut Vec<(Name, Location, (TypeHint, bool))>,
        _is_const: bool,
    ) -> PResult<()> {
        self.parse_binding_list(result, false).map(|_| ())
    }

    fn parse_optional_type(&mut self) -> PResult<(TypeHint, bool)> {
        if self.is_char(b':') {
            self.next_lexeme()?;
            return self.parse_type();
        }
        Ok((TypeHint::Any, false))
    }

    fn should_parse_type_pack(&mut self) -> bool {
        self.tok() == Tok::Dot3
            || (self.tok() == Tok::Name && self.lexer.lookahead().tok == Tok::Dot3)
    }

    fn parse_type_list(&mut self) -> PResult<(Vec<(TypeHint, bool)>, bool, bool)> {
        let mut result = Vec::new();
        let mut names = false;
        loop {
            if self.should_parse_type_pack() {
                self.parse_type_pack()?;
                return Ok((result, true, names));
            }
            if self.tok() == Tok::Name && self.lexer.lookahead().tok == Tok::Char(b':') {
                names = true;
                self.next_lexeme()?;
                self.expect_and_consume(Tok::Char(b':'), None)?;
            }
            result.push(self.parse_type()?);
            if !self.is_char(b',') {
                break;
            }
            self.next_lexeme()?;
            if self.is_char(b')') {
                return self.report(
                    self.cur().location,
                    "Expected type after ',' but got ')' instead".into(),
                );
            }
        }
        Ok((result, false, names))
    }

    fn parse_optional_return_type(&mut self) -> PResult<TypeHint> {
        if self.is_char(b':') || self.tok() == Tok::SkinnyArrow {
            if self.tok() == Tok::SkinnyArrow {
                return self.report(
                    self.cur().location,
                    "Function return type annotations are written after ':' instead of '->'".into(),
                );
            }
            self.next_lexeme()?;
            let old = self.recursion;
            let hint = self.parse_return_type()?;
            if self.is_char(b',') {
                return self.report(
                    self.cur().location,
                    "Expected a statement, got ','; did you forget to wrap the list of return types in parentheses?".into(),
                );
            }
            self.recursion = old;
            return Ok(hint);
        }
        Ok(TypeHint::Any)
    }

    fn parse_return_type(&mut self) -> PResult<TypeHint> {
        self.inc_recursion("type annotation")?;
        let begin = Match::of(&self.cur());
        let begin_loc = self.cur().location;
        if !self.is_char(b'(') {
            if self.should_parse_type_pack() {
                self.parse_type_pack()?;
                return Ok(TypeHint::Any);
            }
            return Ok(self.parse_type()?.0);
        }
        self.next_lexeme()?;
        let (mut result, mut vararg, mut names) = (Vec::new(), false, false);
        if !self.is_char(b')') {
            (result, vararg, names) = self.parse_type_list()?;
        }
        self.expect_match_and_consume(b')', begin)?;
        if self.tok() != Tok::SkinnyArrow && !names {
            if result.len() == 1 {
                let inner = result[0];
                let _ = vararg;
                let t = self.parse_type_suffix(Some(inner), begin_loc)?;
                return Ok(t.0);
            }
            return Ok(result.first().map(|h| h.0).unwrap_or(TypeHint::Any));
        }
        self.parse_function_type_tail(begin_loc, false, result.is_empty())?;
        Ok(TypeHint::Function)
    }

    fn parse_table_indexer(&mut self, begin: Match) -> PResult<()> {
        self.parse_type()?;
        self.expect_match_and_consume(b']', begin)?;
        self.expect_char(b':', "table field")?;
        self.parse_type()?;
        Ok(())
    }

    fn parse_table_type(&mut self) -> PResult<(TypeHint, bool)> {
        self.inc_recursion("type annotation")?;
        let match_brace = Match::of(&self.cur());
        self.expect_char(b'{', "table type")?;
        let mut has_indexer = false;
        let mut has_props = false;
        while !self.is_char(b'}') {
            if self.tok() == Tok::Name
                && self.lexer.lookahead().tok != Tok::Char(b':')
                && (self.is_name("read") || self.is_name("write"))
            {
                self.lexer.next();
            }
            if self.is_char(b'[') {
                let begin = Match::of(&self.cur());
                let begin_loc = self.cur().location;
                self.next_lexeme()?;
                if matches!(self.tok(), Tok::RawString | Tok::QuotedString)
                    && self.lexer.lookahead().tok == Tok::Char(b']')
                {
                    let chars = self.parse_char_array()?;
                    self.expect_match_and_consume(b']', begin)?;
                    self.expect_char(b':', "table field")?;
                    self.parse_type()?;
                    match chars {
                        Some(c) if !c.contains(&0) => has_props = true,
                        _ => {
                            return self.report(
                                begin_loc,
                                "String literal contains malformed escape sequence or \\0".into(),
                            );
                        }
                    }
                } else {
                    if has_indexer {
                        return self
                            .report(begin_loc, "Cannot have more than one table indexer".into());
                    }
                    self.parse_table_indexer(begin)?;
                    has_indexer = true;
                }
            } else if !has_props
                && !has_indexer
                && !(self.tok() == Tok::Name && self.lexer.lookahead().tok == Tok::Char(b':'))
            {
                self.parse_type()?;
                break;
            } else {
                self.parse_name_opt(Some("table field"))?;
                self.expect_char(b':', "table field")?;
                self.parse_type()?;
                has_props = true;
            }
            if self.is_char(b',') || self.is_char(b';') {
                self.next_lexeme()?;
            } else if !self.is_char(b'}') {
                break;
            }
        }
        self.expect_match_and_consume(b'}', match_brace)?;
        Ok((TypeHint::Table, false))
    }

    fn parse_function_type(&mut self, allow_pack: bool) -> PResult<((TypeHint, bool), bool)> {
        self.inc_recursion("type annotation")?;
        let mut force_function = self.is_char(b'<');
        let begin_loc = self.cur().location;
        let has_generics = self.parse_generic_type_list(false)?;
        let parameter_start = Match::of(&self.cur());
        self.expect_char(b'(', "function parameters")?;
        let (mut params, mut vararg, mut names) = (Vec::new(), false, false);
        if !self.is_char(b')') {
            (params, vararg, names) = self.parse_type_list()?;
        }
        self.expect_match_and_consume(b')', parameter_start)?;
        if names {
            force_function = true;
        }
        let return_intro = self.tok() == Tok::SkinnyArrow || self.is_char(b':');
        if params.len() == 1 && !vararg && !force_function && !return_intro {
            if allow_pack {
                return Ok(((TypeHint::Any, false), true));
            }
            return Ok((params[0], false));
        }
        if !force_function && !return_intro && allow_pack {
            return Ok(((TypeHint::Any, false), true));
        }
        self.parse_function_type_tail(begin_loc, has_generics, params.is_empty() && !vararg)?;
        Ok(((TypeHint::Function, false), false))
    }

    fn parse_function_type_tail(
        &mut self,
        begin: Location,
        has_generics: bool,
        no_params: bool,
    ) -> PResult<()> {
        self.inc_recursion("type annotation")?;
        if self.is_char(b':') {
            return self.report(
                self.cur().location,
                "Return types in function type annotations are written after '->' instead of ':'"
                    .into(),
            );
        } else if self.tok() != Tok::SkinnyArrow && !has_generics && no_params {
            return self.report(
                Location::new(begin.begin, self.lexer.prev_location.end),
                "Expected '->' after '()' when parsing function type; did you mean 'nil'?".into(),
            );
        } else {
            self.expect_and_consume(Tok::SkinnyArrow, Some("function type"))?;
        }
        self.parse_return_type()?;
        Ok(())
    }

    fn parse_type_suffix(
        &mut self,
        ty: Option<(TypeHint, bool)>,
        begin: Location,
    ) -> PResult<(TypeHint, bool)> {
        let mut parts = if ty.is_some() { 1 } else { 0 };
        self.inc_recursion("type annotation")?;
        let (mut is_union, mut is_intersection) = (false, false);
        let mut optional_count = 0;
        let mut optional = false;
        let mut hint = ty.map(|t| t.0).unwrap_or(TypeHint::Any);
        loop {
            if self.is_char(b'|') {
                self.next_lexeme()?;
                let old = self.recursion;
                let t = self.parse_simple_type(false)?.0;
                self.recursion = old;
                if t.0 == TypeHint::Nil {
                    optional = true;
                } else if hint != t.0 {
                    hint = if parts == 0 { t.0 } else { TypeHint::Any };
                }
                parts += 1;
                is_union = true;
            } else if self.is_char(b'?') {
                self.next_lexeme()?;
                parts += 1;
                optional_count += 1;
                optional = true;
                is_union = true;
            } else if self.is_char(b'&') {
                self.next_lexeme()?;
                let old = self.recursion;
                self.parse_simple_type(false)?;
                self.recursion = old;
                parts += 1;
                is_intersection = true;
                hint = TypeHint::Any;
            } else if self.tok() == Tok::Dot3 {
                return self.report(
                    self.cur().location,
                    "Unexpected '...' after type annotation".into(),
                );
            } else {
                break;
            }
            if parts > TYPE_LENGTH_LIMIT + optional_count {
                return self.report(
                    self.lexer.prev_location,
                    "Exceeded allowed type length; simplify your type annotation to make the code compile".into(),
                );
            }
        }
        if is_union && is_intersection {
            return self.report(
                Location::new(begin.begin, self.lexer.prev_location.end),
                "Mixing union and intersection types is not allowed; consider wrapping in parentheses.".into(),
            );
        }
        Ok((hint, optional || ty.is_some_and(|t| t.1)))
    }

    fn parse_type(&mut self) -> PResult<(TypeHint, bool)> {
        let old = self.recursion;
        let begin = self.cur().location;
        let mut ty = None;
        if !self.is_char(b'|') && !self.is_char(b'&') {
            ty = Some(self.parse_simple_type(false)?.0);
            self.recursion = old;
        }
        let r = self.parse_type_suffix(ty, begin)?;
        self.recursion = old;
        Ok(r)
    }

    fn parse_simple_type(&mut self, allow_pack: bool) -> PResult<((TypeHint, bool), bool)> {
        self.inc_recursion("type annotation")?;
        let start = self.cur().location;
        match self.tok() {
            Tok::Attribute | Tok::AttributeOpen => self.report(
                start,
                "attributes are not allowed in declaration context".into(),
            ),
            Tok::Reserved(Kw::Nil) => {
                self.next_lexeme()?;
                Ok(((TypeHint::Nil, false), false))
            }
            Tok::Reserved(Kw::True) | Tok::Reserved(Kw::False) => {
                self.next_lexeme()?;
                Ok(((TypeHint::Boolean, false), false))
            }
            Tok::RawString | Tok::QuotedString => {
                if self.parse_char_array()?.is_none() {
                    return self.report(
                        start,
                        "String literal contains malformed escape sequence".into(),
                    );
                }
                Ok(((TypeHint::String, false), false))
            }
            Tok::InterpStringBegin | Tok::InterpStringSimple => {
                self.parse_interp_string()?;
                self.report(
                    start,
                    "Interpolated string literals cannot be used as types".into(),
                )
            }
            Tok::BrokenString => {
                self.next_lexeme()?;
                self.report(
                    start,
                    "Malformed string; did you forget to finish it?".into(),
                )
            }
            Tok::Name => {
                let (name, _) = self.parse_name_opt(Some("type name"))?;
                let mut hint = hint_from_name(&name);
                if self.is_char(b'.') {
                    self.next_lexeme()?;
                    self.parse_name_opt(Some("field name"))?;
                    hint = TypeHint::Any;
                } else if self.tok() == Tok::Dot3 {
                    return self.report(
                        self.cur().location,
                        "Unexpected '...' after type name; type pack is not allowed in this context".into(),
                    );
                } else if &*name == "typeof" {
                    let begin = Match::of(&self.cur());
                    self.expect_char(b'(', "typeof type")?;
                    self.parse_expr(0)?;
                    self.expect_match_and_consume(b')', begin)?;
                    return Ok(((TypeHint::Any, false), false));
                }
                if self.is_char(b'<') {
                    self.parse_type_params()?;
                    hint = TypeHint::Any;
                }
                Ok(((hint, false), false))
            }
            Tok::Char(b'{') => Ok((self.parse_table_type()?, false)),
            Tok::Char(b'(') | Tok::Char(b'<') => self.parse_function_type(allow_pack),
            Tok::Reserved(Kw::Function) => {
                self.next_lexeme()?;
                self.report(
                    start,
                    "Using 'function' as a type annotation is not supported, consider replacing with a function type annotation e.g. '(...any) -> ...any'".into(),
                )
            }
            _ => {
                let loc = Location::new(self.lexer.prev_location.end, start.end);
                self.report(loc, format!("Expected type, got {}", self.describe_cur()))
            }
        }
    }

    fn parse_variadic_argument_type_pack(&mut self) -> PResult<()> {
        if self.tok() == Tok::Name && self.lexer.lookahead().tok == Tok::Dot3 {
            self.parse_name_opt(Some("generic name"))?;
            self.expect_and_consume(Tok::Dot3, Some("generic type pack annotation"))?;
        } else {
            self.parse_type()?;
        }
        Ok(())
    }

    fn parse_type_pack(&mut self) -> PResult<()> {
        if self.tok() == Tok::Dot3 {
            self.next_lexeme()?;
            self.parse_type()?;
        } else {
            self.parse_name_opt(Some("generic name"))?;
            self.expect_and_consume(Tok::Dot3, Some("generic type pack annotation"))?;
        }
        Ok(())
    }

    fn parse_generic_type_list(&mut self, with_defaults: bool) -> PResult<bool> {
        if !self.is_char(b'<') {
            return Ok(false);
        }
        let begin = Match::of(&self.cur());
        self.next_lexeme()?;
        let (mut seen_pack, mut seen_default) = (false, false);
        loop {
            self.parse_name_opt(None)?;
            if self.tok() == Tok::Dot3 || seen_pack {
                seen_pack = true;
                if self.tok() != Tok::Dot3 {
                    return self.report(
                        self.cur().location,
                        "Generic types come before generic type packs".into(),
                    );
                }
                self.next_lexeme()?;
                if with_defaults && self.is_char(b'=') {
                    seen_default = true;
                    self.next_lexeme()?;
                    if self.should_parse_type_pack() {
                        self.parse_type_pack()?;
                    } else {
                        let tloc = self.cur().location;
                        let (_, is_pack) = self.parse_simple_type(true)?;
                        if !is_pack {
                            return self
                                .report(tloc, "Expected type pack after '=', got type".into());
                        }
                    }
                } else if seen_default {
                    return self.report(
                        self.cur().location,
                        "Expected default type pack after type pack name".into(),
                    );
                }
            } else if with_defaults && self.is_char(b'=') {
                seen_default = true;
                self.next_lexeme()?;
                self.parse_type()?;
            } else if seen_default {
                return self.report(
                    self.cur().location,
                    "Expected default type after type name".into(),
                );
            }
            if self.is_char(b',') {
                self.next_lexeme()?;
                if self.is_char(b'>') {
                    return self.report(
                        self.cur().location,
                        "Expected type after ',' but got '>' instead".into(),
                    );
                }
            } else {
                break;
            }
        }
        self.expect_match_and_consume(b'>', begin)?;
        Ok(true)
    }

    fn parse_type_params(&mut self) -> PResult<()> {
        if !self.is_char(b'<') {
            return Ok(());
        }
        let begin = Match::of(&self.cur());
        self.next_lexeme()?;
        let mut first = true;
        loop {
            if self.should_parse_type_pack() {
                self.parse_type_pack()?;
            } else if self.is_char(b'(') {
                let bloc = self.cur().location;
                let (t, is_pack) = self.parse_simple_type(true)?;
                if !is_pack
                    || matches!(
                        self.tok(),
                        Tok::Char(b'|') | Tok::Char(b'?') | Tok::Char(b'&')
                    )
                {
                    self.parse_type_suffix(Some(t), bloc)?;
                }
            } else if first && self.is_char(b'>') {
                break;
            } else {
                self.parse_type()?;
            }
            first = false;
            if self.is_char(b',') {
                self.next_lexeme()?;
            } else {
                break;
            }
        }
        self.expect_match_and_consume(b'>', begin)
    }

    fn unary_op(&self) -> Option<UnaryOp> {
        match self.tok() {
            Tok::Reserved(Kw::Not) => Some(UnaryOp::Not),

            Tok::Char(b'-') => Some(UnaryOp::Minus),
            Tok::Char(b'#') => Some(UnaryOp::Len),
            _ => None,
        }
    }

    fn binary_op(&self) -> Option<BinaryOp> {
        Some(match self.tok() {
            Tok::Char(b'+') => BinaryOp::Add,
            Tok::Char(b'-') => BinaryOp::Sub,
            Tok::Char(b'*') => BinaryOp::Mul,
            Tok::Char(b'/') => BinaryOp::Div,
            Tok::FloorDiv => BinaryOp::FloorDiv,
            Tok::Char(b'%') => BinaryOp::Mod,
            Tok::Char(b'^') => BinaryOp::Pow,
            Tok::Dot2 => BinaryOp::Concat,
            Tok::NotEqual => BinaryOp::CompareNe,
            Tok::Equal => BinaryOp::CompareEq,
            Tok::Char(b'<') => BinaryOp::CompareLt,
            Tok::LessEqual => BinaryOp::CompareLe,
            Tok::Char(b'>') => BinaryOp::CompareGt,
            Tok::GreaterEqual => BinaryOp::CompareGe,
            Tok::Reserved(Kw::And) => BinaryOp::And,
            Tok::Reserved(Kw::Or) => BinaryOp::Or,
            _ => return None,
        })
    }

    fn at_try(&mut self) -> bool {
        if !self.is_name("try") {
            return false;
        }
        let next = self.lexer.lookahead();
        matches!(
            next.tok,
            Tok::Name
                | Tok::Number
                | Tok::Dot3
                | Tok::Reserved(Kw::Nil)
                | Tok::Reserved(Kw::True)
                | Tok::Reserved(Kw::False)
                | Tok::Reserved(Kw::Function)
                | Tok::Reserved(Kw::Not)
                | Tok::Reserved(Kw::If)
        )
    }

    fn at_pipe(&mut self) -> bool {
        if !self.is_char(b'|') {
            return false;
        }
        let at = self.cur().location;
        let next = self.lexer.lookahead();
        next.tok == Tok::Char(b'>') && next.location.begin == at.end
    }

    fn pipe_stage(&mut self, value: Expr, stage: Expr) -> PResult<Expr> {
        let location = stage.location;
        let ExprKind::Call {
            func,
            mut args,
            is_self,
            arg_location,
        } = stage.kind
        else {
            return self.report(
                location,
                "A pipeline stage is a call: write `value |> f(...)`".into(),
            );
        };
        if is_self {
            return self.report(
                location,
                "A pipeline stage cannot be a method call (`obj:m(...)`); call `Module.m(...)` or give the method a name".into(),
            );
        }
        fn pure(expr: &Expr) -> bool {
            match &expr.kind {
                ExprKind::Local { .. } | ExprKind::Global(_) => true,
                ExprKind::IndexName { expr, op: b'.', .. } => pure(expr),
                ExprKind::Instantiate(inner) | ExprKind::Group(inner) => pure(inner),
                _ => false,
            }
        }
        if !pure(&func) {
            return self.report(
                func.location,
                "A pipeline stage calls a name or a field (`|> Module.f(...)`); give the function a name first".into(),
            );
        }
        args.insert(0, value);
        Ok(Expr {
            location,
            kind: ExprKind::Call {
                func,
                args,
                is_self: false,
                arg_location,
            },
        })
    }

    fn priority(op: BinaryOp) -> (u32, u32) {
        match op {
            BinaryOp::Add | BinaryOp::Sub => (6, 6),
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::FloorDiv | BinaryOp::Mod => (7, 7),
            BinaryOp::Pow => (10, 9),
            BinaryOp::Concat => (5, 4),
            BinaryOp::CompareNe
            | BinaryOp::CompareEq
            | BinaryOp::CompareLt
            | BinaryOp::CompareLe
            | BinaryOp::CompareGt
            | BinaryOp::CompareGe => (3, 3),
            BinaryOp::And => (2, 2),
            BinaryOp::Or => (1, 1),
        }
    }

    fn check_binary_confusables(&mut self, limit: u32) -> PResult<()> {
        let c = self.tok();
        if !matches!(c, Tok::Char(b'&') | Tok::Char(b'|') | Tok::Char(b'!')) {
            return Ok(());
        }
        let start = self.cur().location;
        let next = self.lexer.lookahead();
        let adjacent = start.end == next.location.begin;
        if c == Tok::Char(b'&')
            && next.tok == Tok::Char(b'&')
            && adjacent
            && Self::priority(BinaryOp::And).0 > limit
        {
            return self.report(
                Location::new(start.begin, next.location.end),
                "Unexpected '&&'; did you mean 'and'?".into(),
            );
        }
        if c == Tok::Char(b'|')
            && next.tok == Tok::Char(b'|')
            && adjacent
            && Self::priority(BinaryOp::Or).0 > limit
        {
            return self.report(
                Location::new(start.begin, next.location.end),
                "Unexpected '||'; did you mean 'or'?".into(),
            );
        }
        if c == Tok::Char(b'!')
            && next.tok == Tok::Char(b'=')
            && adjacent
            && Self::priority(BinaryOp::CompareNe).0 > limit
        {
            return self.report(
                Location::new(start.begin, next.location.end),
                "Unexpected '!='; did you mean '~='?".into(),
            );
        }
        Ok(())
    }

    pub fn parse_expr(&mut self, limit: u32) -> PResult<Expr> {
        let old = self.recursion;
        self.inc_recursion("expression")?;
        let start = self.cur().location;
        if self.at_try() {
            self.next_lexeme()?;
            let sub = self.parse_expr(0)?;
            self.recursion = old;
            return Ok(Expr {
                location: Location::new(start.begin, sub.location.end),
                kind: ExprKind::Try(Box::new(sub)),
            });
        }
        let mut expr = if let Some(op) = self.unary_op() {
            self.next_lexeme()?;
            let sub = self.parse_expr(8)?;
            Expr {
                location: Location::new(start.begin, sub.location.end),
                kind: ExprKind::Unary {
                    op,
                    expr: Box::new(sub),
                },
            }
        } else if self.is_char(b'!') {
            return self.report(start, "Unexpected '!'; did you mean 'not'?".into());
        } else {
            self.parse_assertion_expr()?
        };
        loop {
            if self.at_pipe() {
                if PIPE_PRIORITY <= limit {
                    break;
                }
                self.next_lexeme()?;
                self.next_lexeme()?;
                let stage = self.parse_expr(PIPE_PRIORITY)?;
                expr = self.pipe_stage(expr, stage)?;
                self.inc_recursion("expression")?;
                continue;
            }
            let op = match self.binary_op() {
                Some(op) => op,
                None => {
                    self.check_binary_confusables(limit)?;
                    break;
                }
            };
            let (left, right) = Self::priority(op);
            if left <= limit {
                break;
            }
            self.next_lexeme()?;
            let next = self.parse_expr(right)?;
            expr = Expr {
                location: Location::new(start.begin, next.location.end),
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(next),
                },
            };
            self.inc_recursion("expression")?;
        }
        self.recursion = old;
        Ok(expr)
    }

    fn parse_name_expr(&mut self, context: Option<&str>) -> PResult<Expr> {
        let (name, loc) = self.parse_name_opt(context)?;
        if let Some(&local) = self.local_map.get(&name) {
            let l = &self.locals[local as usize];
            if (l.function_depth as usize) < self.type_function_depth {
                return self.report(
                    self.cur().location,
                    format!("Type function cannot reference outer local '{name}'"),
                );
            }
            let upvalue = l.function_depth as usize != self.function_stack.len() - 1;
            return Ok(Expr {
                location: loc,
                kind: ExprKind::Local { local, upvalue },
            });
        }
        Ok(Expr {
            location: loc,
            kind: ExprKind::Global(name),
        })
    }

    fn parse_prefix_expr(&mut self) -> PResult<Expr> {
        if self.is_char(b'(') {
            let start = self.cur().location.begin;
            let match_paren = Match::of(&self.cur());
            self.next_lexeme()?;
            let expr = self.parse_expr(0)?;
            let mut end = self.cur().location.end;
            if !self.is_char(b')') {
                let suggestion = if self.is_char(b'=') {
                    "; did you mean to use '{' when defining a table?"
                } else {
                    ""
                };
                return Err(self.expect_match_fail(Tok::Char(b')'), match_paren, suggestion));
            }
            self.next_lexeme()?;
            end = end.max_pos(end);
            return Ok(Expr {
                location: Location::new(start, end),
                kind: ExprKind::Group(Box::new(expr)),
            });
        }
        self.parse_name_expr(Some("expression"))
    }

    fn parse_primary_expr(&mut self, as_statement: bool) -> PResult<Expr> {
        let start = self.cur().location.begin;
        let mut expr = self.parse_prefix_expr()?;
        let old = self.recursion;
        loop {
            if self.is_char(b'.') {
                self.next_lexeme()?;
                let (index, iloc) = self.parse_name_opt(None)?;
                expr = Expr {
                    location: Location::new(start, iloc.end),
                    kind: ExprKind::IndexName {
                        expr: Box::new(expr),
                        index,
                        index_location: iloc,
                        op: b'.',
                    },
                };
            } else if self.is_char(b'[') {
                let match_bracket = Match::of(&self.cur());
                self.next_lexeme()?;
                let index = self.parse_expr(0)?;
                let end = self.cur().location.end;
                self.expect_match_and_consume(b']', match_bracket)?;
                expr = Expr {
                    location: Location::new(start, end),
                    kind: ExprKind::IndexExpr {
                        expr: Box::new(expr),
                        index: Box::new(index),
                    },
                };
            } else if self.is_char(b':') {
                self.next_lexeme()?;
                let (index, iloc) = self.parse_name_opt(Some("method name"))?;
                let func = Expr {
                    location: Location::new(start, iloc.end),
                    kind: ExprKind::IndexName {
                        expr: Box::new(expr),
                        index,
                        index_location: iloc,
                        op: b':',
                    },
                };
                if self.is_char(b'<') && self.lexer.lookahead().tok == Tok::Char(b'<') {
                    self.parse_type_instantiation()?;
                }
                expr = self.parse_function_args(func, true)?;
            } else if self.is_char(b'(') {
                if !as_statement && expr.location.end.line != self.cur().location.begin.line {
                    return self.report(self.cur().location, AMBIGUOUS.into());
                }
                expr = self.parse_function_args(expr, false)?;
            } else if matches!(
                self.tok(),
                Tok::Char(b'{') | Tok::RawString | Tok::QuotedString
            ) {
                expr = self.parse_function_args(expr, false)?;
            } else if self.is_char(b'<') && self.lexer.lookahead().tok == Tok::Char(b'<') {
                self.parse_type_instantiation()?;
                let loc = Location::new(start, self.lexer.prev_location.end);
                expr = Expr {
                    location: loc,
                    kind: ExprKind::Instantiate(Box::new(expr)),
                };
            } else {
                break;
            }
            self.inc_recursion("expression")?;
        }
        self.recursion = old;
        Ok(expr)
    }

    fn parse_type_instantiation(&mut self) -> PResult<()> {
        let begin = Match::of(&self.cur());
        self.next_lexeme()?;
        self.parse_type_params()?;
        self.expect_match_and_consume(b'>', begin)
    }

    fn parse_assertion_expr(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        let expr = self.parse_simple_expr()?;
        if self.tok() == Tok::DoubleColon {
            self.next_lexeme()?;
            let (hint, _) = self.parse_type()?;
            let loc = Location::new(start.begin, self.lexer.prev_location.end);
            return Ok(Expr {
                location: loc,
                kind: ExprKind::TypeAssertion {
                    expr: Box::new(expr),
                    hint,
                },
            });
        }
        Ok(expr)
    }

    fn parse_simple_expr(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        match self.tok() {
            Tok::Attribute | Tok::AttributeOpen => {
                let (attrs, _) = self.parse_attributes()?;
                if !self.is_kw(Kw::Function) {
                    return self.report(
                        start,
                        format!(
                            "Expected 'function' declaration after attribute, but got {} instead",
                            self.describe_cur()
                        ),
                    );
                }
                let m = Match::of(&self.cur());
                self.next_lexeme()?;
                let (f, _) = self.parse_function_body(false, m, None, None, attrs, false)?;
                Ok(Expr {
                    location: f.location,
                    kind: ExprKind::Function(f),
                })
            }
            Tok::Reserved(Kw::Nil) => {
                self.next_lexeme()?;
                Ok(Expr {
                    location: start,
                    kind: ExprKind::Nil,
                })
            }
            Tok::Reserved(Kw::True) => {
                self.next_lexeme()?;
                Ok(Expr {
                    location: start,
                    kind: ExprKind::Bool(true),
                })
            }
            Tok::Reserved(Kw::False) => {
                self.next_lexeme()?;
                Ok(Expr {
                    location: start,
                    kind: ExprKind::Bool(false),
                })
            }
            Tok::Reserved(Kw::Function) => {
                let m = Match::of(&self.cur());
                self.next_lexeme()?;
                let (f, _) = self.parse_function_body(
                    false,
                    m,
                    None,
                    None,
                    FunctionAttrs::default(),
                    false,
                )?;
                Ok(Expr {
                    location: f.location,
                    kind: ExprKind::Function(f),
                })
            }
            Tok::Number => self.parse_number(),
            Tok::RawString | Tok::QuotedString | Tok::InterpStringSimple => self.parse_string(),
            Tok::InterpStringBegin => self.parse_interp_string(),
            Tok::BrokenString => {
                self.next_lexeme()?;
                self.report(
                    start,
                    "Malformed string; did you forget to finish it?".into(),
                )
            }
            Tok::BrokenInterpDoubleBrace => {
                self.next_lexeme()?;
                self.report(start, "Double braces are not permitted within interpolated strings; did you mean '\\{'?".into())
            }
            Tok::Dot3 => {
                if self.function_stack.last().unwrap().vararg {
                    self.next_lexeme()?;
                    Ok(Expr {
                        location: start,
                        kind: ExprKind::Varargs,
                    })
                } else {
                    self.next_lexeme()?;
                    self.report(
                        start,
                        "Cannot use '...' outside of a vararg function".into(),
                    )
                }
            }
            Tok::Char(b'{') => self.parse_table_constructor(),
            Tok::Reserved(Kw::If) => self.parse_if_else_expr(),
            _ => self.parse_primary_expr(false),
        }
    }

    fn parse_call_list(&mut self) -> PResult<(Vec<Expr>, Location)> {
        if self.is_char(b'(') {
            let arg_start = self.cur().location.end;
            let m = Match::of(&self.cur());
            self.next_lexeme()?;
            let mut args = Vec::new();
            if !self.is_char(b')') {
                args = self.parse_expr_list()?;
            }
            let end = self.cur().location;
            self.expect_match_and_consume(b')', m)?;
            Ok((args, Location::new(arg_start, end.end)))
        } else if self.is_char(b'{') {
            let arg_start = self.cur().location.end;
            let e = self.parse_table_constructor()?;
            Ok((
                vec![e],
                Location::new(arg_start, self.lexer.prev_location.end),
            ))
        } else {
            let loc = self.cur().location;
            Ok((vec![self.parse_string()?], loc))
        }
    }

    fn parse_function_args(&mut self, func: Expr, is_self: bool) -> PResult<Expr> {
        if self.is_char(b'(') {
            let arg_start = self.cur().location.end;
            if func.location.end.line != self.cur().location.begin.line {
                return self.report(self.cur().location, AMBIGUOUS.into());
            }
            let m = Match::of(&self.cur());
            self.next_lexeme()?;
            let mut args = Vec::new();
            if !self.is_char(b')') {
                args = self.parse_expr_list()?;
            }
            let end = self.cur().location;
            self.expect_match_and_consume(b')', m)?;
            let location = Location::new(func.location.begin, end.end);
            return Ok(Expr {
                location,
                kind: ExprKind::Call {
                    func: Box::new(func),
                    args,
                    is_self,
                    arg_location: Location::new(arg_start, end.end),
                },
            });
        }
        if self.is_char(b'{') {
            let arg_start = self.cur().location.end;
            let e = self.parse_table_constructor()?;
            let location = Location::new(func.location.begin, e.location.end);
            let arg_location = Location::new(arg_start, self.lexer.prev_location.end);
            return Ok(Expr {
                location,
                kind: ExprKind::Call {
                    func: Box::new(func),
                    args: vec![e],
                    is_self,
                    arg_location,
                },
            });
        }
        if matches!(self.tok(), Tok::RawString | Tok::QuotedString) {
            let arg_location = self.cur().location;
            let e = self.parse_string()?;
            let location = Location::new(func.location.begin, e.location.end);
            return Ok(Expr {
                location,
                kind: ExprKind::Call {
                    func: Box::new(func),
                    args: vec![e],
                    is_self,
                    arg_location,
                },
            });
        }
        if is_self && self.cur().location.begin.line != func.location.end.line {
            return self.report(
                func.location,
                "Expected function call arguments after '('".into(),
            );
        }
        self.report(
            Location::new(func.location.begin, self.cur().location.begin),
            format!(
                "Expected '(', '{{' or <string> when parsing function call, got {}",
                self.describe_cur()
            ),
        )
    }

    fn parse_table_constructor(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        let match_brace = Match::of(&self.cur());
        self.expect_char(b'{', "table literal")?;
        let mut items = Vec::new();
        while !self.is_char(b'}') {
            if self.is_char(b'[') {
                let mb = Match::of(&self.cur());
                self.next_lexeme()?;
                let key = self.parse_expr(0)?;
                self.expect_match_and_consume(b']', mb)?;
                self.expect_char(b'=', "table field")?;
                let value = self.parse_expr(0)?;
                items.push(TableItem {
                    kind: TableItemKind::General,
                    key: Some(key),
                    value,
                });
            } else if self.tok() == Tok::Name && self.lexer.lookahead().tok == Tok::Char(b'=') {
                let (name, nloc) = self.parse_name_opt(Some("table field"))?;
                self.expect_char(b'=', "table field")?;
                let mut value = self.parse_expr(0)?;
                if let ExprKind::Function(f) = &mut value.kind {
                    Rc::make_mut(f).debugname = Some(name.clone());
                }
                let key = Expr {
                    location: nloc,
                    kind: ExprKind::String(Rc::from(name.as_bytes())),
                };
                items.push(TableItem {
                    kind: TableItemKind::Record,
                    key: Some(key),
                    value,
                });
            } else {
                let value = self.parse_expr(0)?;
                items.push(TableItem {
                    kind: TableItemKind::List,
                    key: None,
                    value,
                });
            }
            if self.is_char(b',') || self.is_char(b';') {
                self.next_lexeme()?;
            } else if self.is_char(b'[') || self.tok() == Tok::Name {
                return self.report(
                    self.cur().location,
                    "Expected ',' after table constructor element".into(),
                );
            } else if !self.is_char(b'}') {
                break;
            }
        }
        let end = self.cur().location;
        self.expect_match_and_consume(b'}', match_brace)?;
        Ok(Expr {
            location: Location::new(start.begin, end.end),
            kind: ExprKind::Table(items),
        })
    }

    fn parse_if_else_expr(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        self.next_lexeme()?;
        let mut cond_local = None;
        let cond;
        let then_expr;
        if self.is_kw(Kw::Local)
            || (self.is_name("const") && self.lexer.lookahead().tok == Tok::Name)
        {
            let is_const = self.is_name("const");
            self.next_lexeme()?;
            let (name, loc, hint) = self.parse_binding()?;
            if self.is_char(b',') {
                return self.report(
                    self.cur().location,
                    "Expected '=' after variable name in 'if local', got ','; only a single binding is allowed".into(),
                );
            }
            self.expect_char(b'=', "if local declaration")?;
            cond = self.parse_expr(0)?;
            self.expect_and_consume(Tok::Reserved(Kw::Then), Some("if then else expression"))?;
            let begin = self.save_locals();
            cond_local = Some(self.push_local(name, loc, is_const, hint));
            then_expr = self.parse_expr(0)?;
            self.restore_locals(begin);
        } else {
            cond = self.parse_expr(0)?;
            self.expect_and_consume(Tok::Reserved(Kw::Then), Some("if then else expression"))?;
            then_expr = self.parse_expr(0)?;
        }
        let else_expr = if self.is_kw(Kw::Elseif) {
            let old = self.recursion;
            self.inc_recursion("expression")?;
            let e = self.parse_if_else_expr()?;
            self.recursion = old;
            e
        } else {
            self.expect_and_consume(Tok::Reserved(Kw::Else), Some("if then else expression"))?;
            self.parse_expr(0)?
        };
        Ok(Expr {
            location: Location::new(start.begin, else_expr.location.end),
            kind: ExprKind::IfElse {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
                cond_local,
            },
        })
    }

    fn parse_char_array(&mut self) -> PResult<Option<Vec<u8>>> {
        let lexeme = self.cur();
        let data = lexeme.data(self.source);
        let value = if matches!(lexeme.tok, Tok::QuotedString | Tok::InterpStringSimple) {
            fixup_quoted_string(data)
        } else {
            Some(fixup_multiline_string(data))
        };
        self.next_lexeme()?;
        Ok(value)
    }

    fn parse_string(&mut self) -> PResult<Expr> {
        let location = self.cur().location;
        match self.parse_char_array()? {
            Some(v) => Ok(Expr {
                location,
                kind: ExprKind::String(Rc::from(v)),
            }),
            None => self.report(
                location,
                "String literal contains malformed escape sequence".into(),
            ),
        }
    }

    fn parse_interp_string(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        let mut strings = Vec::new();
        let mut exprs = Vec::new();
        let mut end;
        loop {
            let lexeme = self.cur();
            end = lexeme.location;
            let data = lexeme.data(self.source);
            let Some(fixed) = fixup_quoted_string(data) else {
                self.next_lexeme()?;
                return self.report(
                    Location::new(start.begin, end.end),
                    "Interpolated string literal contains malformed escape sequence".into(),
                );
            };
            self.next_lexeme()?;
            strings.push(Rc::from(fixed));
            if matches!(lexeme.tok, Tok::InterpStringEnd | Tok::InterpStringSimple) {
                break;
            }
            match self.tok() {
                Tok::InterpStringMid | Tok::InterpStringEnd => {
                    return self.report(
                        end,
                        "Malformed interpolated string, expected expression inside '{}'".into(),
                    );
                }
                Tok::BrokenString => {
                    return self.report(
                        end,
                        "Malformed interpolated string; did you forget to add a '`'?".into(),
                    );
                }
                _ => exprs.push(self.parse_expr(0)?),
            }
            match self.tok() {
                Tok::InterpStringBegin | Tok::InterpStringMid | Tok::InterpStringEnd => {}
                Tok::BrokenInterpDoubleBrace => {
                    return self.report(
                        end,
                        "Double braces are not permitted within interpolated strings; did you mean '\\{'?".into(),
                    );
                }
                Tok::BrokenString | Tok::Eof => {
                    let message = if self.lexer.peek_brace_stack_top()
                        == Some(BraceType::InterpolatedString)
                    {
                        "Malformed interpolated string; did you forget to add a '}'?"
                    } else {
                        "Malformed interpolated string; did you forget to add a '`'?"
                    };
                    let loc = if self.tok() == Tok::BrokenString {
                        self.next_lexeme()?;
                        self.lexer.prev_location
                    } else {
                        self.lexer.prev_location
                    };
                    return self.report(loc, message.into());
                }
                _ => {
                    return self.report(
                        end,
                        format!("Malformed interpolated string, got {}", self.describe_cur()),
                    );
                }
            }
        }
        Ok(Expr {
            location: Location::new(start.begin, end.end),
            kind: ExprKind::InterpString { strings, exprs },
        })
    }

    fn parse_number(&mut self) -> PResult<Expr> {
        let start = self.cur().location;
        let raw: Vec<u8> = self
            .cur_name()
            .iter()
            .copied()
            .filter(|&c| c != b'_')
            .collect();
        self.next_lexeme()?;
        if raw.last() == Some(&b'i') {
            let body = &raw[..raw.len() - 1];
            let parsed = if body.starts_with(b"0x") || body.starts_with(b"0X") {
                parse_u64(&body[2..], 16).map(|v| v as i64)
            } else if body.starts_with(b"0b") || body.starts_with(b"0B") {
                parse_u64(&body[2..], 2).map(|v| v as i64)
            } else {
                match std::str::from_utf8(body)
                    .ok()
                    .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
                {
                    None => Err(NumError::Malformed),
                    Some(s) => s.parse::<i64>().map_err(|_| NumError::Overflow),
                }
            };
            return match parsed {
                Ok(v) => Ok(Expr {
                    location: start,
                    kind: ExprKind::Integer(v),
                }),
                Err(NumError::Malformed) => self.report(start, "Malformed integer".into()),
                Err(NumError::Overflow) => self.report(start, "Integer overflow".into()),
            };
        }
        match parse_double(&raw) {
            Some(v) => Ok(Expr {
                location: start,
                kind: ExprKind::Number(v),
            }),
            None => self.report(start, "Malformed number".into()),
        }
    }
}

const AMBIGUOUS: &str = "Ambiguous syntax: this looks like an argument list for a function call, but could also be a start of new statement; use ';' to separate statements";

enum NumError {
    Malformed,
    Overflow,
}

fn parse_u64(digits: &[u8], base: u32) -> Result<u64, NumError> {
    if digits.is_empty() {
        return Err(NumError::Malformed);
    }
    let mut v: u64 = 0;
    let mut overflow = false;
    for &c in digits {
        let d = (c as char).to_digit(base).ok_or(NumError::Malformed)?;
        match v
            .checked_mul(base as u64)
            .and_then(|x| x.checked_add(d as u64))
        {
            Some(x) => v = x,
            None => overflow = true,
        }
    }
    if overflow {
        Err(NumError::Overflow)
    } else {
        Ok(v)
    }
}

fn parse_double(data: &[u8]) -> Option<f64> {
    if data.len() > 2 && data[0] == b'0' && (data[1] == b'b' || data[1] == b'B') {
        let digits = &data[2..];
        if digits.starts_with(b"0b") || digits.starts_with(b"0B") {
            return None;
        }
        return match parse_u64(digits, 2) {
            Ok(v) => Some(v as f64),
            Err(NumError::Overflow) => Some(u64::MAX as f64),
            Err(NumError::Malformed) => None,
        };
    }
    if data.len() > 2 && data[0] == b'0' && (data[1] == b'x' || data[1] == b'X') {
        return match parse_u64(&data[2..], 16) {
            Ok(v) => Some(v as f64),
            Err(NumError::Overflow) => Some(u64::MAX as f64),
            Err(NumError::Malformed) => None,
        };
    }
    let (v, used) = crate::num::strtod(data);
    if used == 0 || used != data.len() {
        return None;
    }
    Some(v)
}

trait MaxPos {
    fn max_pos(self, other: Position) -> Position;
}

impl MaxPos for Position {
    fn max_pos(self, other: Position) -> Position {
        if (self.line, self.column) >= (other.line, other.column) {
            self
        } else {
            other
        }
    }
}

pub fn parse(source: &[u8]) -> Result<Chunk, ParseError> {
    Parser::new(source).parse_chunk()
}
