use crate::ast::*;
use crate::lexer::{self, Comment, Token, TokenKind};
use crate::text::{LineIndex, Span};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParseError {
    pub span: Span,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Parsed {
    pub chunk: Chunk,
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub errors: Vec<ParseError>,
    pub lines: LineIndex,
}

pub fn parse(source: &str) -> Parsed {
    let lexed = lexer::lex(source);
    let lines = LineIndex::new(source);
    let mut errors: Vec<ParseError> = lexed
        .errors
        .iter()
        .map(|error| ParseError {
            span: error.span,
            message: error.message.clone(),
        })
        .collect();
    let filtered: Option<Vec<Token>> = (!lexed.errors.is_empty()).then(|| {
        lexed
            .tokens
            .iter()
            .copied()
            .filter(|token| token.kind != TokenKind::Error)
            .collect()
    });
    let tokens: &[Token] = filtered.as_deref().unwrap_or(&lexed.tokens);
    let mut parser = Parser {
        source,
        tokens,
        at: 0,
        errors: Vec::new(),
        next_expr: 0,
        next_decl: 0,
        lines: &lines,
        depth: 0,
        vararg: true,
        loops: 0,
        blocks: 0,
        functions: 0,
        exports: Vec::new(),
        has_module_return: false,
    };
    let block = parser.block();
    if parser.kind() != TokenKind::Eof {
        let token = parser.token();
        parser.error(
            token.span,
            format!("Expected <eof>, got {}", parser.describe(token)),
        );
    }
    let chunk = Chunk {
        block,
        expr_count: parser.next_expr,
        decl_count: parser.next_decl,
    };
    errors.append(&mut parser.errors);
    errors.sort_by_key(|error| error.span.start);
    Parsed {
        chunk,
        tokens: lexed.tokens,
        comments: lexed.comments,
        errors,
        lines,
    }
}

const MAX_DEPTH: u32 = 100;

const EXPORT_RETURN_CONFLICT: &str =
    "Exporting values is not compatible with top-level return (export/return conflict)";

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    at: usize,
    errors: Vec<ParseError>,
    next_expr: u32,
    next_decl: u32,
    lines: &'a LineIndex,
    depth: u32,
    vararg: bool,
    loops: u32,
    blocks: u32,
    functions: u32,
    exports: Vec<String>,
    has_module_return: bool,
}

fn binary_op(kind: TokenKind) -> Option<(BinaryOp, u8, u8)> {
    use TokenKind::*;
    Some(match kind {
        Plus => (BinaryOp::Add, 6, 6),
        Minus => (BinaryOp::Sub, 6, 6),
        Star => (BinaryOp::Mul, 7, 7),
        Slash => (BinaryOp::Div, 7, 7),
        DoubleSlash => (BinaryOp::FloorDiv, 7, 7),
        Percent => (BinaryOp::Mod, 7, 7),
        Caret => (BinaryOp::Pow, 10, 9),
        Concat => (BinaryOp::Concat, 5, 4),
        Equal => (BinaryOp::Equal, 3, 3),
        NotEqual => (BinaryOp::NotEqual, 3, 3),
        Less => (BinaryOp::Less, 3, 3),
        LessEqual => (BinaryOp::LessEqual, 3, 3),
        Greater => (BinaryOp::Greater, 3, 3),
        GreaterEqual => (BinaryOp::GreaterEqual, 3, 3),
        And => (BinaryOp::And, 2, 2),
        Or => (BinaryOp::Or, 1, 1),
        _ => return None,
    })
}

fn compound_op(kind: TokenKind) -> Option<BinaryOp> {
    use TokenKind::*;
    Some(match kind {
        PlusAssign => BinaryOp::Add,
        MinusAssign => BinaryOp::Sub,
        StarAssign => BinaryOp::Mul,
        SlashAssign => BinaryOp::Div,
        DoubleSlashAssign => BinaryOp::FloorDiv,
        PercentAssign => BinaryOp::Mod,
        CaretAssign => BinaryOp::Pow,
        ConcatAssign => BinaryOp::Concat,
        _ => return None,
    })
}

const UNARY_PRIORITY: u8 = 8;

fn ends_block(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::End | TokenKind::Else | TokenKind::Elseif | TokenKind::Until | TokenKind::Eof
    )
}

impl<'a> Parser<'a> {
    fn token(&self) -> Token {
        self.tokens[self.at.min(self.tokens.len() - 1)]
    }

    fn kind(&self) -> TokenKind {
        self.token().kind
    }

    fn peek(&self, ahead: usize) -> Token {
        self.tokens[(self.at + ahead).min(self.tokens.len() - 1)]
    }

    fn text(&self, token: Token) -> &'a str {
        &self.source[token.span.range()]
    }

    fn is_name(&self, text: &str) -> bool {
        let token = self.token();
        token.kind == TokenKind::Name && self.text(token) == text
    }

    fn previous_end(&self) -> u32 {
        if self.at == 0 {
            0
        } else {
            self.tokens[self.at - 1].span.end
        }
    }

    fn bump(&mut self) -> Token {
        let token = self.token();
        if token.kind != TokenKind::Eof {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        if self.kind() == kind {
            self.bump();
            true
        } else {
            false
        }
    }

    fn describe(&self, token: Token) -> String {
        match token.kind {
            TokenKind::Name => format!("'{}'", self.text(token)),
            TokenKind::Number => format!("'{}'", self.text(token)),
            TokenKind::Eof => "<eof>".to_owned(),
            kind if kind.is_string() => "string".to_owned(),
            kind => kind.describe().to_owned(),
        }
    }

    fn error(&mut self, span: Span, message: String) {
        if self
            .errors
            .last()
            .is_some_and(|last| last.span.start == span.start)
        {
            return;
        }
        self.errors.push(ParseError { span, message });
    }

    fn expect(&mut self, kind: TokenKind, context: &str) -> bool {
        if self.eat(kind) {
            return true;
        }
        let token = self.token();
        let message = format!(
            "Expected {} when parsing {context}, got {}",
            kind.describe(),
            self.describe(token)
        );
        self.error(self.error_span(token), message);
        false
    }

    fn expect_close(&mut self, kind: TokenKind, open: Token) -> bool {
        if self.eat(kind) {
            return true;
        }
        let token = self.token();
        let open_line = self.lines.position(open.span.start).line;
        let here = self.lines.position(token.span.start).line;
        let message = if open_line != here {
            format!(
                "Expected {} (to close {} at line {}), got {}",
                kind.describe(),
                open.kind.describe(),
                open_line + 1,
                self.describe(token)
            )
        } else {
            format!(
                "Expected {} (to close {} at column {}), got {}",
                kind.describe(),
                open.kind.describe(),
                self.lines.position(open.span.start).column + 1,
                self.describe(token)
            )
        };
        self.error(self.error_span(token), message);
        false
    }

    fn error_span(&self, token: Token) -> Span {
        if token.kind == TokenKind::Eof {
            let end = self.previous_end();
            Span::new(end, end)
        } else {
            token.span
        }
    }

    fn expr_id(&mut self) -> ExprId {
        let id = ExprId(self.next_expr);
        self.next_expr += 1;
        id
    }

    fn decl_id(&mut self) -> DeclId {
        let id = DeclId(self.next_decl);
        self.next_decl += 1;
        id
    }

    fn expr(&mut self, span: Span, kind: ExprKind) -> Expr {
        Expr {
            id: self.expr_id(),
            span,
            kind,
        }
    }

    fn name(&mut self, context: &str) -> Name {
        let token = self.token();
        if token.kind == TokenKind::Name {
            self.bump();
            return Name {
                text: self.text(token).to_owned(),
                span: token.span,
            };
        }
        let message = format!(
            "Expected identifier when parsing {context}, got {}",
            self.describe(token)
        );
        self.error(self.error_span(token), message);
        Name::missing(self.previous_end())
    }

    fn member_name(&mut self, context: &str) -> Name {
        let token = self.token();
        if token.kind.is_keyword()
            && self.lines.position(token.span.start).line
                == self.lines.position(self.previous_end()).line
        {
            self.bump();
            self.error(
                token.span,
                format!(
                    "Expected identifier when parsing {context}, got {}",
                    self.describe(token)
                ),
            );
            return Name {
                text: self.text(token).to_owned(),
                span: token.span,
            };
        }
        self.name(context)
    }

    fn loop_block(&mut self) -> Block {
        self.loops += 1;

        let body = self.block();
        self.loops -= 1;
        body
    }

    fn block(&mut self) -> Block {
        self.blocks += 1;
        let block = self.block_statements();
        self.blocks -= 1;
        block
    }

    fn block_statements(&mut self) -> Block {
        let start = self.token().span.start;
        let mut stats = Vec::new();
        loop {
            let kind = self.kind();
            if ends_block(kind) {
                break;
            }
            let before = self.at;
            let stat = self.statement();
            let last = match stat.kind {
                StatKind::Return(_) => Some("return"),
                StatKind::Break => Some("break"),
                StatKind::Continue => Some("continue"),
                _ => None,
            };
            stats.push(stat);
            self.eat(TokenKind::Semicolon);
            if self.at == before {
                let token = self.bump();
                stats.push(Stat {
                    span: token.span,
                    kind: StatKind::Error,
                });
            }
            if let Some(last) = last
                && !ends_block(self.kind())
            {
                let token = self.token();
                self.error(
                    token.span,
                    format!(
                        "Expected 'end' or <eof> after '{last}', got {}",
                        self.describe(token)
                    ),
                );
            }
        }
        let end = self.previous_end().max(start);
        Block {
            stats,
            span: Span::new(start, end),
        }
    }

    fn statement(&mut self) -> Stat {
        self.depth += 1;
        let stat = if self.depth > MAX_DEPTH {
            let token = self.bump();
            self.error(token.span, "Exceeded the allowed nesting depth".to_owned());
            Stat {
                span: token.span,
                kind: StatKind::Error,
            }
        } else {
            self.statement_inner()
        };
        self.depth -= 1;
        stat
    }

    fn statement_inner(&mut self) -> Stat {
        let token = self.token();
        let start = token.span.start;
        let kind = match token.kind {
            TokenKind::If => self.if_statement(),
            TokenKind::While => {
                self.bump();
                let condition = self.expression();
                self.expect(TokenKind::Do, "while loop");
                let body = self.loop_block();
                self.expect_close(TokenKind::End, token);
                StatKind::While { condition, body }
            }
            TokenKind::Do => {
                self.bump();
                let body = self.block();
                self.expect_close(TokenKind::End, token);
                StatKind::Do(body)
            }
            TokenKind::For => self.for_statement(token),
            TokenKind::Repeat => {
                self.bump();
                let body = self.loop_block();
                self.expect_close(TokenKind::Until, token);
                let condition = self.expression();
                StatKind::Repeat { body, condition }
            }
            TokenKind::Function => self.function_statement(Vec::new()),
            TokenKind::Local => self.local_statement(Vec::new()),
            TokenKind::Return => {
                self.bump();
                let values = if ends_block(self.kind()) || self.kind() == TokenKind::Semicolon {
                    Vec::new()
                } else {
                    self.expression_list()
                };
                if self.functions == 0 {
                    if !self.exports.is_empty() {
                        self.error(
                            Span::new(start, self.previous_end().max(start)),
                            EXPORT_RETURN_CONFLICT.to_owned(),
                        );
                    }
                    self.has_module_return = true;
                }
                StatKind::Return(values)
            }
            TokenKind::Break => {
                let token = self.bump();
                if self.loops == 0 {
                    self.error(
                        token.span,
                        "break statement must be inside a loop".to_owned(),
                    );
                }
                StatKind::Break
            }
            TokenKind::At => {
                let attributes = self.attributes();
                match self.kind() {
                    TokenKind::Function => self.function_statement(attributes),
                    TokenKind::Local => self.local_statement(attributes),
                    TokenKind::Name if self.text(self.token()) == "export" => {
                        self.bump();
                        self.export_value(attributes, start)
                    }
                    TokenKind::Name if self.text(self.token()) == "const" => {
                        self.bump();
                        self.local_after_keyword(attributes, true, start)
                    }
                    _ => {
                        let token = self.token();
                        self.error(
                            token.span,
                            format!(
                                "Expected 'function' or 'local function' after an attribute, got {}",
                                self.describe(token)
                            ),
                        );
                        StatKind::Error
                    }
                }
            }
            TokenKind::Name => match self.contextual() {
                Some(kind) => kind,
                None => self.expression_statement(),
            },
            _ => self.expression_statement(),
        };
        Stat {
            span: Span::new(start, self.previous_end().max(start)),
            kind,
        }
    }

    fn contextual(&mut self) -> Option<StatKind> {
        let token = self.token();
        let next = self.peek(1);
        match self.text(token) {
            "continue" if !continues_expression(next.kind) => {
                let token = self.bump();
                if self.loops == 0 {
                    self.error(
                        token.span,
                        "continue statement must be inside a loop".to_owned(),
                    );
                }
                Some(StatKind::Continue)
            }
            "type" if next.kind == TokenKind::Name || next.kind == TokenKind::Function => {
                self.bump();
                Some(self.type_alias(false, false))
            }
            "export" if next.kind == TokenKind::Name && self.text(next) == "type" => {
                self.bump();
                self.bump();
                Some(self.type_alias(true, false))
            }
            "opaque" if next.kind == TokenKind::Name && self.text(next) == "type" => {
                self.bump();
                self.bump();
                Some(self.type_alias(false, true))
            }
            "export"
                if next.kind == TokenKind::Name
                    && self.text(next) == "opaque"
                    && self.peek(2).kind == TokenKind::Name
                    && self.text(self.peek(2)) == "type" =>
            {
                self.bump();
                self.bump();
                self.bump();
                Some(self.type_alias(true, true))
            }
            "export"
                if matches!(next.kind, TokenKind::Local | TokenKind::Function)
                    || (next.kind == TokenKind::Name && self.text(next) == "const") =>
            {
                self.bump();
                Some(self.export_value(Vec::new(), token.span.start))
            }
            "const" if matches!(next.kind, TokenKind::Name | TokenKind::Function) => {
                self.bump();
                Some(self.local_after_keyword(Vec::new(), true, token.span.start))
            }
            "declare"
                if next.kind == TokenKind::Function
                    || (next.kind == TokenKind::Name
                        && (matches!(self.text(next), "class" | "extern")
                            || self.peek(2).kind == TokenKind::Colon)) =>
            {
                self.bump();
                Some(self.declaration())
            }
            _ => None,
        }
    }

    fn attributes(&mut self) -> Vec<Attribute> {
        let mut attributes = Vec::new();
        while self.kind() == TokenKind::At {
            let at = self.bump();
            if self.kind() == TokenKind::LeftBracket {
                let open = self.bump();
                if self.kind() == TokenKind::RightBracket {
                    let close = self.token();
                    self.error(
                        open.span.cover(close.span),
                        "Attribute list cannot be empty".to_owned(),
                    );
                }
                while self.kind() != TokenKind::RightBracket {
                    let name = self.name("attribute name");
                    if matches!(
                        self.kind(),
                        TokenKind::LeftParen
                            | TokenKind::LeftBrace
                            | TokenKind::String
                            | TokenKind::LongString
                            | TokenKind::InterpSimple
                    ) {
                        self.call_args();
                    }
                    attributes.push(Attribute {
                        span: name.span,
                        name,
                    });
                    if !self.eat(TokenKind::Comma) {
                        break;
                    }
                }
                self.expect_close(TokenKind::RightBracket, open);
                continue;
            }
            let name = self.name("attribute");
            attributes.push(Attribute {
                span: at.span.cover(name.span),
                name,
            });
        }
        attributes
    }

    fn if_statement(&mut self) -> StatKind {
        let open = self.bump();
        self.if_clauses(open)
    }

    fn at_condition_local(&self) -> bool {
        self.kind() == TokenKind::Local
            || (self.kind() == TokenKind::Name
                && self.text(self.token()) == "const"
                && self.peek(1).kind == TokenKind::Name)
    }

    fn if_clauses(&mut self, open: Token) -> StatKind {
        if self.at_condition_local() {
            let start = self.token().span.start;
            self.bump();
            let binding = self.binding("if local declaration");
            if self.kind() == TokenKind::Comma {
                let token = self.token();
                self.error(token.span, "Expected '=' after variable name in 'if local', got ','; only a single binding is allowed".to_owned());
            }
            self.expect(TokenKind::Assign, "if local declaration");
            let value = self.expression();
            let condition = self.expr(binding.name.span, ExprKind::Name(binding.name.clone()));
            let local = Stat {
                span: Span::new(start, self.previous_end().max(start)),
                kind: StatKind::Local {
                    bindings: vec![binding],
                    values: vec![value],
                },
            };
            let kind = self.if_body(open, condition);
            let end = self.previous_end().max(start);
            let inner = Stat {
                span: Span::new(start, end),
                kind,
            };
            return StatKind::Do(Block {
                stats: vec![local, inner],
                span: Span::new(start, end),
            });
        }
        let condition = self.expression();
        self.if_body(open, condition)
    }

    fn if_body(&mut self, open: Token, condition: Expr) -> StatKind {
        self.expect(TokenKind::Then, "if statement");
        let body = self.block();
        let mut clauses = vec![(condition, body)];
        let mut otherwise = None;
        loop {
            match self.kind() {
                TokenKind::Elseif => {
                    self.bump();
                    if self.at_condition_local() {
                        let start = self.token().span.start;
                        let kind = self.if_clauses(open);
                        let span = Span::new(start, self.previous_end().max(start));
                        otherwise = Some(Block {
                            stats: vec![Stat { span, kind }],
                            span,
                        });
                        break;
                    }
                    let condition = self.expression();
                    self.expect(TokenKind::Then, "elseif clause");
                    let body = self.block();
                    clauses.push((condition, body));
                }
                TokenKind::Else => {
                    self.bump();
                    otherwise = Some(self.block());
                    self.expect_close(TokenKind::End, open);
                    break;
                }
                _ => {
                    self.expect_close(TokenKind::End, open);
                    break;
                }
            }
        }
        StatKind::If { clauses, otherwise }
    }

    fn for_statement(&mut self, open: Token) -> StatKind {
        self.bump();
        let first = self.binding("for loop");
        if self.eat(TokenKind::Assign) {
            let start = self.expression();
            self.expect(TokenKind::Comma, "numeric for loop");
            let end = self.expression();
            let step = if self.eat(TokenKind::Comma) {
                Some(self.expression())
            } else {
                None
            };
            self.expect(TokenKind::Do, "for loop");
            let body = self.loop_block();
            self.expect_close(TokenKind::End, open);
            return StatKind::NumericFor {
                binding: first,
                start,
                end,
                step,
                body,
            };
        }
        let mut bindings = vec![first];
        while self.eat(TokenKind::Comma) {
            bindings.push(self.binding("for loop"));
        }
        self.expect(TokenKind::In, "for loop");
        let values = self.expression_list();
        self.expect(TokenKind::Do, "for loop");
        let body = self.loop_block();
        self.expect_close(TokenKind::End, open);
        StatKind::GenericFor {
            bindings,
            values,
            body,
        }
    }

    fn function_statement(&mut self, attributes: Vec<Attribute>) -> StatKind {
        let open = self.bump();
        let first = self.name("function name");
        let mut target = self.expr(first.span, ExprKind::Name(first.clone()));
        let mut path = vec![first];
        let mut method = None;
        loop {
            match self.kind() {
                TokenKind::Dot => {
                    self.bump();
                    let name = self.name("function name");
                    let span = target.span.cover(name.span);
                    target = self.expr(
                        span,
                        ExprKind::Member {
                            object: Box::new(target),
                            name: name.clone(),
                        },
                    );
                    path.push(name);
                }
                TokenKind::Colon => {
                    self.bump();
                    method = Some(self.name("method name"));
                    break;
                }
                _ => break,
            }
        }
        let self_param = method.as_ref().map(|method| Binding {
            id: self.decl_id(),
            name: Name {
                text: "self".to_owned(),
                span: Span::empty(method.span.end),
            },
            annotation: None,
        });
        let mut body = self.function_body(open);
        body.self_param = self_param;
        StatKind::Function {
            attributes,
            path,
            method,
            target,
            body,
        }
    }

    fn local_statement(&mut self, attributes: Vec<Attribute>) -> StatKind {
        let start = self.token().span.start;
        self.bump();
        self.local_after_keyword(attributes, false, start)
    }

    fn local_after_keyword(
        &mut self,
        attributes: Vec<Attribute>,
        is_const: bool,
        start: u32,
    ) -> StatKind {
        if self.kind() == TokenKind::Function {
            let open = self.bump();
            let name = self.name("local function name");
            let binding = Binding {
                id: self.decl_id(),
                name,
                annotation: None,
            };
            let body = self.function_body(open);
            return StatKind::LocalFunction {
                attributes,
                binding,
                body,
            };
        }
        if !attributes.is_empty() {
            let token = self.token();
            self.error(
                token.span,
                "Expected 'function' after an attribute".to_owned(),
            );
        }
        let mut bindings = vec![self.binding("local declaration")];
        while self.eat(TokenKind::Comma) {
            bindings.push(self.binding("local declaration"));
        }
        let values = if self.eat(TokenKind::Assign) {
            self.expression_list()
        } else {
            Vec::new()
        };
        if is_const {
            let spreads = values.last().is_some_and(|value: &Expr| {
                matches!(value.kind, ExprKind::Call { .. } | ExprKind::Vararg)
            });
            if !spreads && values.len() != bindings.len() {
                self.error(
                    Span::new(start, self.previous_end().max(start)),
                    "Missing initializer in const declaration".to_owned(),
                );
            }
        }
        StatKind::Local { bindings, values }
    }

    fn export_value(&mut self, attributes: Vec<Attribute>, start: u32) -> StatKind {
        let at = Span::new(start, self.previous_end().max(start));
        if self.blocks != 1 {
            self.error(
                at,
                "'export' may only be applied to top-level statements".to_owned(),
            );
        }
        if self.has_module_return {
            self.error(at, EXPORT_RETURN_CONFLICT.to_owned());
        }
        let kind = match self.kind() {
            TokenKind::Function => self.local_after_keyword(attributes, true, start),
            TokenKind::Local => {
                if self.peek(1).kind == TokenKind::Function {
                    self.error(at, "'export' must be followed by an identifier or 'function'; try removing 'local'".to_owned());
                }
                self.bump();
                self.local_after_keyword(attributes, false, start)
            }
            _ => {
                self.bump();
                if self.kind() == TokenKind::Function {
                    self.error(
                        at,
                        "'export' must be followed by an identifier or 'function'".to_owned(),
                    );
                }
                self.local_after_keyword(attributes, true, start)
            }
        };
        let names: Vec<Name> = match &kind {
            StatKind::Local { bindings, .. } => bindings
                .iter()
                .map(|binding| binding.name.clone())
                .collect(),
            StatKind::LocalFunction { binding, .. } => vec![binding.name.clone()],
            _ => Vec::new(),
        };
        for name in names {
            if self.exports.contains(&name.text) {
                self.error(
                    name.span,
                    format!("Duplicate exported identifier '{}'", name.text),
                );
            } else {
                self.exports.push(name.text);
            }
        }
        kind
    }

    fn binding(&mut self, context: &str) -> Binding {
        let name = self.name(context);
        let annotation = if self.eat(TokenKind::Colon) {
            Some(self.type_expr())
        } else {
            None
        };
        Binding {
            id: self.decl_id(),
            name,
            annotation,
        }
    }

    fn expression_statement(&mut self) -> StatKind {
        let token = self.token();
        if token.kind == TokenKind::Name
            && self.text(token) == "try"
            && starts_try(self.peek(1).kind)
        {
            return StatKind::Call(self.subexpression(0));
        }
        let mut target = self.primary_expression();
        while self.kind() == TokenKind::PipeForward {
            self.bump();
            let stage = self.subexpression(PIPE_PRIORITY);
            target = self.pipe_stage(target, stage);
        }
        if self.kind() == TokenKind::Assign || self.kind() == TokenKind::Comma {
            let mut targets = vec![target];
            while self.eat(TokenKind::Comma) {
                targets.push(self.primary_expression());
            }
            for target in &targets {
                self.check_assignable(target);
            }
            self.expect(TokenKind::Assign, "assignment");
            let values = self.expression_list();
            return StatKind::Assign { targets, values };
        }
        if let Some(op) = compound_op(self.kind()) {
            self.check_assignable(&target);
            self.bump();
            let value = self.expression();
            return StatKind::CompoundAssign { target, op, value };
        }
        if matches!(target.kind, ExprKind::Call { .. }) {
            return StatKind::Call(target);
        }
        if !matches!(target.kind, ExprKind::Error) {
            let token = self.token();
            let message = if token.kind == TokenKind::Eof || ends_block(token.kind) {
                "Incomplete statement: expected assignment or a function call".to_owned()
            } else {
                format!(
                    "Incomplete statement: expected assignment or a function call, got {}",
                    self.describe(token)
                )
            };
            self.error(target.span, message);
        }
        StatKind::Call(target)
    }

    fn check_assignable(&mut self, target: &Expr) {
        if !matches!(
            target.kind,
            ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. } | ExprKind::Error
        ) {
            self.error(
                target.span,
                "Assigned expression must be a variable or a field".to_owned(),
            );
        }
    }

    fn expression_list(&mut self) -> Vec<Expr> {
        let mut values = vec![self.expression()];
        while self.eat(TokenKind::Comma) {
            values.push(self.expression());
        }
        values
    }

    fn type_alias(&mut self, export: bool, opaque: bool) -> StatKind {
        if self.kind() == TokenKind::Function {
            let open = self.bump();
            let name = self.name("type function name");

            let decl = self.decl_id();
            let body = self.function_body(open);
            return StatKind::TypeFunction {
                export,
                name,
                decl,
                body,
            };
        }
        let name = self.name("type name");
        let decl = self.decl_id();
        let (generics, packs) = if self.kind() == TokenKind::Less {
            self.generic_list(true)
        } else {
            (Vec::new(), Vec::new())
        };
        self.expect(TokenKind::Assign, "type alias");
        let value = self.type_expr();
        StatKind::TypeAlias {
            export,
            name,
            decl,
            generics,
            packs,
            value,
            opaque,
        }
    }

    fn declaration(&mut self) -> StatKind {
        if self.kind() == TokenKind::Function {
            self.bump();
            let name = self.name("declared function name");
            let (generics, packs) = if self.kind() == TokenKind::Less {
                self.generic_list(false)
            } else {
                (Vec::new(), Vec::new())
            };
            let open = self.token();
            self.expect(TokenKind::LeftParen, "declared function");
            let (params, vararg, vararg_pack) = self.function_type_params(true);
            self.expect_close(TokenKind::RightParen, open);
            let returns = if self.eat(TokenKind::Colon) {
                self.return_type()
            } else {
                TypePack {
                    span: Span::empty(self.previous_end()),
                    types: Vec::new(),
                    tail: None,
                }
            };
            return StatKind::DeclareFunction {
                name,
                generics,
                packs,
                params,
                vararg,
                vararg_pack,
                returns,
            };
        }
        if self.is_name("extern") {
            self.bump();
            if self.is_name("type") {
                self.bump();
            }
            return self.class_declaration();
        }
        if self.is_name("class") {
            self.bump();
            return self.class_declaration();
        }
        let name = self.name("declared global");
        self.expect(TokenKind::Colon, "declared global");
        let value = self.type_expr();
        StatKind::DeclareGlobal { name, value }
    }

    fn class_declaration(&mut self) -> StatKind {
        let open = self.peek(0);
        let name = self.name("declared class name");
        let superclass = if self.is_name("extends") {
            self.bump();
            Some(self.name("superclass name"))
        } else {
            None
        };
        if self.is_name("with") {
            self.bump();
        }
        let mut members = Vec::new();
        let mut indexer = None;
        loop {
            match self.kind() {
                TokenKind::End | TokenKind::Eof => break,
                TokenKind::Function => {
                    let open = self.bump();
                    let member = self.name("method name");
                    let (generics, packs) = if self.kind() == TokenKind::Less {
                        self.generic_list(false)
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    let paren = self.token();
                    self.expect(TokenKind::LeftParen, "method declaration");
                    let (params, vararg, vararg_pack) = self.function_type_params(true);
                    self.expect_close(TokenKind::RightParen, paren);
                    let returns = if self.eat(TokenKind::Colon) {
                        self.return_type()
                    } else {
                        TypePack {
                            span: Span::empty(self.previous_end()),
                            types: Vec::new(),
                            tail: None,
                        }
                    };
                    let span = open.span.cover(Span::empty(self.previous_end()));
                    members.push(ClassMember {
                        name: member,
                        method: true,
                        value: TypeExpr {
                            span,
                            kind: TypeExprKind::Function {
                                generics,
                                packs,
                                params,
                                vararg,
                                vararg_pack,
                                returns,
                            },
                        },
                    });
                }
                TokenKind::LeftBracket => {
                    self.bump();
                    let key = self.type_expr();
                    self.expect(TokenKind::RightBracket, "class indexer");
                    self.expect(TokenKind::Colon, "class indexer");
                    let value = self.type_expr();
                    indexer = Some((key, value));
                }
                TokenKind::Name => {
                    let member = self.name("property name");
                    self.expect(TokenKind::Colon, "property declaration");
                    let value = self.type_expr();
                    members.push(ClassMember {
                        name: member,
                        method: false,
                        value,
                    });
                }
                _ => {
                    let token = self.bump();
                    self.error(
                        token.span,
                        format!("Expected a class member, got {}", self.describe(token)),
                    );
                }
            }
            self.eat(TokenKind::Comma);
        }
        self.expect_close(TokenKind::End, open);
        StatKind::DeclareClass {
            name,
            superclass,
            members,
            indexer,
        }
    }

    fn function_body(&mut self, open: Token) -> FunctionBody {
        let start = open.span.start;
        let (generics, packs) = if self.kind() == TokenKind::Less {
            self.generic_list(false)
        } else {
            (Vec::new(), Vec::new())
        };
        let paren = self.token();
        let params_start = paren.span.start;
        let mut params = Vec::new();
        let mut vararg = None;
        if self.expect(TokenKind::LeftParen, "function") {
            if self.kind() != TokenKind::RightParen {
                loop {
                    if self.kind() == TokenKind::Ellipsis {
                        let dots = self.bump();
                        let annotation = if self.eat(TokenKind::Colon) {
                            Some(self.vararg_annotation())
                        } else {
                            None
                        };
                        vararg = Some((dots.span, annotation));
                        break;
                    }
                    if self.kind() != TokenKind::Name {
                        let token = self.token();
                        self.error(
                            self.error_span(token),
                            format!(
                                "Expected identifier when parsing function parameter, got {}",
                                self.describe(token)
                            ),
                        );
                        break;
                    }
                    params.push(self.binding("function parameter"));
                    if !self.eat(TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect_close(TokenKind::RightParen, paren);
        }
        let params_span = Span::new(params_start, self.previous_end().max(params_start));
        let returns = if self.eat(TokenKind::Colon) {
            Some(self.return_type())
        } else {
            None
        };
        let outer = std::mem::replace(&mut self.vararg, vararg.is_some());
        let outer_loops = std::mem::replace(&mut self.loops, 0);
        self.functions += 1;
        let body = self.block();
        self.functions -= 1;
        self.vararg = outer;
        self.loops = outer_loops;
        self.expect_close(TokenKind::End, open);
        FunctionBody {
            span: Span::new(start, self.previous_end().max(start)),
            generics,
            packs,
            self_param: None,
            params,
            vararg,
            returns,
            body,
            params_span,
        }
    }

    fn vararg_annotation(&mut self) -> TypeExpr {
        let token = self.token();
        if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Ellipsis {
            let name = self.name("generic pack");
            self.bump();
            return TypeExpr {
                span: name.span,
                kind: TypeExprKind::Reference {
                    prefix: None,
                    name,
                    args: Vec::new(),
                },
            };
        }
        self.type_expr()
    }

    fn generic_list(&mut self, defaults: bool) -> (Vec<GenericDecl>, Vec<GenericDecl>) {
        let open = self.bump();
        let mut generics = Vec::new();
        let mut packs = Vec::new();
        loop {
            if self.kind() == TokenKind::Greater {
                let token = self.token();
                self.error(
                    token.span,
                    "Expected identifier when parsing generic type list, got '>'".to_owned(),
                );
                break;
            }
            let name = self.name("generic type");
            let pack = self.eat(TokenKind::Ellipsis);
            let default = if defaults && self.eat(TokenKind::Assign) {
                if pack {
                    if self.kind() == TokenKind::LeftParen {
                        self.type_pack_or_type();
                    } else {
                        self.return_type();
                    }
                    None
                } else {
                    Some(self.type_expr())
                }
            } else {
                None
            };
            let decl = GenericDecl {
                id: self.decl_id(),
                name,
                default,
            };
            if pack {
                packs.push(decl);
            } else {
                generics.push(decl);
            }
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect_close(TokenKind::Greater, open);
        (generics, packs)
    }

    pub(crate) fn expression(&mut self) -> Expr {
        self.depth += 1;
        let expr = if self.depth > MAX_DEPTH {
            let token = self.bump();
            self.error(token.span, "Exceeded the allowed nesting depth".to_owned());

            self.expr(token.span, ExprKind::Error)
        } else {
            self.subexpression(0)
        };
        self.depth -= 1;
        expr
    }

    fn subexpression(&mut self, limit: u8) -> Expr {
        let token = self.token();
        if token.kind == TokenKind::Name
            && self.text(token) == "try"
            && starts_try(self.peek(1).kind)
        {
            self.bump();
            let inner = self.subexpression(0);
            let span = token.span.cover(inner.span);
            return self.expr(span, ExprKind::Try(Box::new(inner)));
        }
        let unary = match token.kind {
            TokenKind::Not => Some(UnaryOp::Not),
            TokenKind::Minus => Some(UnaryOp::Negate),
            TokenKind::Hash => Some(UnaryOp::Length),
            _ => None,
        };
        let mut left = if let Some(op) = unary {
            self.bump();
            let operand = self.subexpression(UNARY_PRIORITY);
            let span = token.span.cover(operand.span);
            self.expr(
                span,
                ExprKind::Unary {
                    op,
                    operand: Box::new(operand),
                },
            )
        } else {
            self.assertion_expression()
        };
        loop {
            if self.kind() == TokenKind::PipeForward {
                if PIPE_PRIORITY <= limit {
                    break;
                }
                self.bump();
                let stage = self.subexpression(PIPE_PRIORITY);
                left = self.pipe_stage(left, stage);
                continue;
            }
            let Some((op, left_priority, right_priority)) = binary_op(self.kind()) else {
                break;
            };
            if left_priority <= limit {
                break;
            }
            self.bump();
            let right = self.subexpression(right_priority);
            let span = left.span.cover(right.span);
            left = self.expr(
                span,
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn pipe_stage(&mut self, value: Expr, stage: Expr) -> Expr {
        let span = stage.span;
        match stage.kind {
            ExprKind::Call {
                callee,
                method: None,
                mut args,
                args_span,
                closed,
            } => {
                fn named(expr: &Expr) -> bool {
                    match &expr.kind {
                        ExprKind::Name(_) => true,
                        ExprKind::Member { object, .. } => named(object),
                        ExprKind::Paren(inner) => named(inner),
                        _ => false,
                    }
                }
                if !named(&callee) {
                    self.error(
                        callee.span,
                        "A pipeline stage calls a name or a field (`|> Module.f(...)`); give the function a name first".to_owned(),
                    );
                }
                args.insert(0, value);
                self.expr(
                    span,
                    ExprKind::Call {
                        callee,
                        method: None,
                        args,
                        args_span,
                        closed,
                    },
                )
            }
            ExprKind::Call {
                method: Some(_), ..
            } => {
                self.error(
                    span,
                    "A pipeline stage cannot be a method call (`obj:m(...)`); call `Module.m(...)` or give the method a name".to_owned(),
                );
                self.expr(span, stage.kind)
            }
            kind => {
                self.error(
                    span,
                    "A pipeline stage is a call: write `value |> f(...)`".to_owned(),
                );
                self.expr(span, kind)
            }
        }
    }

    fn assertion_expression(&mut self) -> Expr {
        let mut expr = self.simple_expression();
        while self.eat(TokenKind::DoubleColon) {
            let annotation = self.type_expr();
            let span = expr.span.cover(annotation.span);
            expr = self.expr(
                span,
                ExprKind::Assertion {
                    expr: Box::new(expr),
                    annotation,
                },
            );
        }
        expr
    }

    fn simple_expression(&mut self) -> Expr {
        let token = self.token();
        match token.kind {
            TokenKind::Nil => {
                self.bump();
                self.expr(token.span, ExprKind::Nil)
            }
            TokenKind::True => {
                self.bump();
                self.expr(token.span, ExprKind::True)
            }
            TokenKind::False => {
                self.bump();
                self.expr(token.span, ExprKind::False)
            }
            TokenKind::Number if self.text(token).ends_with('i') => {
                self.bump();
                let value = lexer::parse_integer(self.text(token)).unwrap_or_else(|message| {
                    self.error(token.span, message.to_owned());
                    0
                });
                self.expr(token.span, ExprKind::Integer(value))
            }
            TokenKind::Number => {
                self.bump();
                let value = lexer::parse_number(self.text(token)).unwrap_or(0.0);
                self.expr(token.span, ExprKind::Number(value))
            }
            TokenKind::String | TokenKind::LongString | TokenKind::InterpSimple => {
                self.bump();
                let value = lexer::decode_string(self.text(token), token.kind);
                self.expr(token.span, ExprKind::String(value))
            }
            TokenKind::InterpBegin => self.interpolated(),
            TokenKind::Ellipsis => {
                self.bump();
                if !self.vararg {
                    self.error(
                        token.span,
                        "Cannot use '...' outside of a vararg function".to_owned(),
                    );
                }
                self.expr(token.span, ExprKind::Vararg)
            }
            TokenKind::LeftBrace => self.table(),
            TokenKind::Function => {
                let open = self.bump();
                let body = self.function_body(open);
                self.expr(body.span, ExprKind::Function(Box::new(body)))
            }
            TokenKind::If => self.if_expression(),
            TokenKind::At => {
                self.attributes();
                if self.kind() == TokenKind::Function {
                    let open = self.bump();
                    let body = self.function_body(open);
                    self.expr(body.span, ExprKind::Function(Box::new(body)))
                } else {
                    let token = self.token();
                    self.error(
                        token.span,
                        "Expected 'function' after an attribute".to_owned(),
                    );
                    self.expr(Span::empty(token.span.start), ExprKind::Error)
                }
            }
            _ => self.primary_expression(),
        }
    }

    fn interpolated(&mut self) -> Expr {
        let first = self.bump();
        let mut parts = vec![lexer::decode_string(self.text(first), first.kind)];
        let mut exprs = Vec::new();
        let end;
        loop {
            if self.kind() == TokenKind::InterpEnd || self.kind() == TokenKind::InterpMid {
                let token = self.token();
                self.error(
                    token.span,
                    "Malformed interpolated string, expected expression inside '{}'".to_owned(),
                );
            } else {
                exprs.push(self.expression());
            }
            let token = self.token();
            match token.kind {
                TokenKind::InterpMid => {
                    self.bump();
                    parts.push(lexer::decode_string(self.text(token), token.kind));
                }
                TokenKind::InterpEnd => {
                    self.bump();
                    parts.push(lexer::decode_string(self.text(token), token.kind));
                    end = token.span.end;
                    break;
                }
                _ => {
                    self.error(
                        self.error_span(token),
                        format!(
                            "Malformed interpolated string, expected '}}', got {}",
                            self.describe(token)
                        ),
                    );
                    end = self.previous_end();
                    break;
                }
            }
        }
        self.expr(
            Span::new(first.span.start, end),
            ExprKind::Interpolated { parts, exprs },
        )
    }

    fn if_expression(&mut self) -> Expr {
        let open = self.bump();
        self.if_expression_clauses(open)
    }

    fn if_expression_clauses(&mut self, open: Token) -> Expr {
        let binding = if self.at_condition_local() {
            self.bump();
            let binding = self.binding("if local declaration");
            if self.kind() == TokenKind::Comma {
                let token = self.token();
                self.error(token.span, "Expected '=' after variable name in 'if local', got ','; only a single binding is allowed".to_owned());
            }
            self.expect(TokenKind::Assign, "if local declaration");
            Some(binding)
        } else {
            None
        };
        let condition = self.expression();
        self.expect(TokenKind::Then, "if-then-else expression");
        let then = self.expression();
        let mut elseifs = Vec::new();
        let mut nested = None;
        while self.eat(TokenKind::Elseif) {
            if self.at_condition_local() {
                nested = Some(self.if_expression_clauses(open));
                break;
            }
            let condition = self.expression();
            self.expect(TokenKind::Then, "if-then-else expression");
            let value = self.expression();
            elseifs.push((condition, value));
        }
        let otherwise = if let Some(nested) = nested {
            nested
        } else if self.expect(TokenKind::Else, "if-then-else expression") {
            self.expression()
        } else {
            let at = self.previous_end();
            self.expr(Span::empty(at), ExprKind::Error)
        };
        let span = open
            .span
            .cover(otherwise.span)
            .cover(Span::empty(self.previous_end()));
        self.expr(
            span,
            ExprKind::IfElse {
                binding,
                condition: Box::new(condition),
                then: Box::new(then),
                elseifs,
                otherwise: Box::new(otherwise),
            },
        )
    }

    fn table(&mut self) -> Expr {
        let open = self.bump();
        let mut fields = Vec::new();
        loop {
            match self.kind() {
                TokenKind::RightBrace => break,
                TokenKind::LeftBracket => {
                    let bracket = self.bump();
                    let key = self.expression();
                    self.expect_close(TokenKind::RightBracket, bracket);
                    self.expect(TokenKind::Assign, "table field");
                    let value = self.expression();
                    fields.push(TableField::Keyed { key, value });
                }
                TokenKind::Name if self.peek(1).kind == TokenKind::Assign => {
                    let name = self.name("table field");
                    self.bump();
                    let value = self.expression();
                    fields.push(TableField::Named { name, value });
                }
                kind if ends_block(kind) || kind == TokenKind::RightParen => break,
                _ => {
                    let before = self.at;
                    let value = self.expression();
                    fields.push(TableField::Positional(value));
                    if self.at == before {
                        break;
                    }
                }
            }
            if !self.eat(TokenKind::Comma) && !self.eat(TokenKind::Semicolon) {
                break;
            }
        }
        self.expect_close(TokenKind::RightBrace, open);
        let span = Span::new(open.span.start, self.previous_end());
        self.expr(span, ExprKind::Table(fields))
    }

    fn primary_expression(&mut self) -> Expr {
        let token = self.token();
        let mut expr = match token.kind {
            TokenKind::Name => {
                self.bump();
                let name = Name {
                    text: self.text(token).to_owned(),
                    span: token.span,
                };
                self.expr(token.span, ExprKind::Name(name))
            }
            TokenKind::LeftParen => {
                self.bump();
                let inner = self.expression();
                self.expect_close(TokenKind::RightParen, token);
                let span = Span::new(token.span.start, self.previous_end());
                self.expr(span, ExprKind::Paren(Box::new(inner)))
            }
            _ => {
                let message = format!(
                    "Expected identifier when parsing expression, got {}",
                    self.describe(token)
                );
                self.error(self.error_span(token), message);
                let at = if token.kind == TokenKind::Eof {
                    self.previous_end()
                } else {
                    token.span.start
                };
                return self.expr(Span::empty(at), ExprKind::Error);
            }
        };
        loop {
            let token = self.token();
            match token.kind {
                TokenKind::Less if self.peek(1).kind == TokenKind::Less => {
                    let args = self.type_instantiation();
                    let span = Span::new(expr.span.start, self.previous_end());
                    expr = self.expr(
                        span,
                        ExprKind::Instantiate {
                            expr: Box::new(expr),
                            args,
                        },
                    );
                }
                TokenKind::Dot => {
                    self.bump();
                    let name = self.member_name("field name");
                    let span = expr.span.cover(token.span).cover(name.span);
                    expr = self.expr(
                        span,
                        ExprKind::Member {
                            object: Box::new(expr),
                            name,
                        },
                    );
                }
                TokenKind::LeftBracket => {
                    self.bump();
                    let key = self.expression();
                    self.expect_close(TokenKind::RightBracket, token);
                    let span = Span::new(expr.span.start, self.previous_end());
                    expr = self.expr(
                        span,
                        ExprKind::Index {
                            object: Box::new(expr),
                            key: Box::new(key),
                        },
                    );
                }
                TokenKind::Colon => {
                    self.bump();
                    let method = self.member_name("method name");
                    if self.kind() == TokenKind::Less && self.peek(1).kind == TokenKind::Less {
                        let _ = self.type_instantiation();
                    }
                    let (args, args_span, closed) = if matches!(
                        self.kind(),
                        TokenKind::LeftParen
                            | TokenKind::LeftBrace
                            | TokenKind::String
                            | TokenKind::LongString
                            | TokenKind::InterpSimple
                    ) {
                        self.call_args()
                    } else {
                        let next = self.token();
                        if !method.is_missing() {
                            self.error(
                                self.error_span(next),
                                format!(
                                    "Expected '(', '{{' or <string> when parsing function call, got {}",
                                    self.describe(next)
                                ),
                            );
                        }
                        (Vec::new(), Span::empty(method.span.end), false)
                    };
                    let span = Span::new(expr.span.start, self.previous_end().max(method.span.end));
                    expr = self.expr(
                        span,
                        ExprKind::Call {
                            callee: Box::new(expr),
                            method: Some(method),
                            args,
                            args_span,
                            closed,
                        },
                    );
                }
                TokenKind::LeftParen
                | TokenKind::LeftBrace
                | TokenKind::String
                | TokenKind::LongString
                | TokenKind::InterpSimple => {
                    if token.kind == TokenKind::LeftParen
                        && self.lines.position(token.span.start).line
                            != self.lines.position(self.previous_end()).line
                    {
                        self.error(
                            token.span,
                            "Ambiguous syntax: this looks like an argument list for a function call, but could also be a start of new statement; use ';' to separate statements".to_owned(),
                        );
                    }
                    let (args, args_span, closed) = self.call_args();
                    let span = Span::new(expr.span.start, self.previous_end());
                    expr = self.expr(
                        span,
                        ExprKind::Call {
                            callee: Box::new(expr),
                            method: None,
                            args,
                            args_span,
                            closed,
                        },
                    );
                }
                _ => break,
            }
        }
        expr
    }

    fn call_args(&mut self) -> (Vec<Expr>, Span, bool) {
        let token = self.token();
        match token.kind {
            TokenKind::LeftParen => {
                self.bump();
                let args = if self.kind() == TokenKind::RightParen {
                    Vec::new()
                } else {
                    self.expression_list()
                };
                let closed = self.expect_close(TokenKind::RightParen, token);
                (
                    args,
                    Span::new(token.span.start, self.previous_end()),
                    closed,
                )
            }
            TokenKind::LeftBrace => {
                let table = self.table();
                let span = table.span;
                (vec![table], span, true)
            }
            _ => {
                self.bump();
                let value = lexer::decode_string(self.text(token), token.kind);
                let arg = self.expr(token.span, ExprKind::String(value));
                (vec![arg], token.span, true)
            }
        }
    }

    pub(crate) fn type_expr(&mut self) -> TypeExpr {
        self.depth += 1;
        let ty = if self.depth > MAX_DEPTH {
            let token = self.bump();
            self.error(token.span, "Exceeded the allowed nesting depth".to_owned());
            TypeExpr {
                span: token.span,

                kind: TypeExprKind::Error,
            }
        } else {
            self.union_type()
        };
        self.depth -= 1;
        ty
    }

    fn union_type(&mut self) -> TypeExpr {
        let start = self.token().span.start;
        let leading = matches!(self.kind(), TokenKind::Pipe | TokenKind::Ampersand);
        if leading {
            self.bump();
        }
        let first = self.optional_type();
        match self.kind() {
            kind @ (TokenKind::Pipe | TokenKind::Ampersand) => {
                let union = kind == TokenKind::Pipe;
                let types = self.type_operands(first, union);
                TypeExpr {
                    span: Span::new(start, self.previous_end()),
                    kind: if union {
                        TypeExprKind::Union(types)
                    } else {
                        TypeExprKind::Intersection(types)
                    },
                }
            }
            _ => first,
        }
    }

    fn type_operands(&mut self, first: TypeExpr, union: bool) -> Vec<TypeExpr> {
        let (own, other) = if union {
            (TokenKind::Pipe, TokenKind::Ampersand)
        } else {
            (TokenKind::Ampersand, TokenKind::Pipe)
        };
        let mut types = vec![first];
        let mut reported = false;
        loop {
            if self.eat(own) {
                types.push(self.optional_type());
            } else if self.kind() == other {
                let token = self.bump();
                if !reported {
                    reported = true;
                    self.error(
                        token.span,
                        "Mixing union and intersection types is not allowed; consider wrapping in parentheses."
                            .to_owned(),
                    );
                }
                types.push(self.optional_type());
            } else {
                break;
            }
        }
        types
    }

    fn optional_type(&mut self) -> TypeExpr {
        let mut ty = self.simple_type();
        while self.kind() == TokenKind::Question {
            let mark = self.bump();
            ty = TypeExpr {
                span: ty.span.cover(mark.span),
                kind: TypeExprKind::Optional(Box::new(ty)),
            };
        }
        ty
    }

    fn simple_type(&mut self) -> TypeExpr {
        let token = self.token();
        match token.kind {
            TokenKind::Nil => {
                self.bump();
                TypeExpr {
                    span: token.span,
                    kind: TypeExprKind::Nil,
                }
            }
            TokenKind::True | TokenKind::False => {
                self.bump();
                TypeExpr {
                    span: token.span,
                    kind: TypeExprKind::BooleanSingleton(token.kind == TokenKind::True),
                }
            }
            TokenKind::String | TokenKind::LongString | TokenKind::InterpSimple => {
                self.bump();
                TypeExpr {
                    span: token.span,
                    kind: TypeExprKind::StringSingleton(lexer::decode_string(
                        self.text(token),
                        token.kind,
                    )),
                }
            }
            TokenKind::Name
                if self.text(token) == "typeof" && self.peek(1).kind == TokenKind::LeftParen =>
            {
                self.bump();
                let paren = self.bump();
                let expr = self.expression();
                self.expect_close(TokenKind::RightParen, paren);
                TypeExpr {
                    span: Span::new(token.span.start, self.previous_end()),
                    kind: TypeExprKind::Typeof(Box::new(expr)),
                }
            }
            TokenKind::Name => {
                self.bump();
                if self.text(token) == "typeof" {
                    self.error(token.span, "Expected '(' after 'typeof'".to_owned());
                }
                let mut name = Name {
                    text: self.text(token).to_owned(),
                    span: token.span,
                };
                let mut prefix = None;
                if self.kind() == TokenKind::Dot {
                    self.bump();
                    prefix = Some(name);
                    name = self.name("type name");
                }
                let args = if self.kind() == TokenKind::Less {
                    self.type_args()
                } else {
                    Vec::new()
                };
                TypeExpr {
                    span: Span::new(token.span.start, self.previous_end()),
                    kind: TypeExprKind::Reference { prefix, name, args },
                }
            }
            TokenKind::LeftBrace => self.table_type(),
            TokenKind::LeftParen | TokenKind::Less => self.function_type(),
            TokenKind::Function => {
                self.bump();
                self.error(
                    token.span,
                    "Unexpected 'function' in a type; function types are written '(T) -> U'"
                        .to_owned(),
                );
                self.function_type()
            }
            _ => {
                let message = format!("Expected type, got {}", self.describe(token));
                self.error(self.error_span(token), message);
                TypeExpr {
                    span: Span::empty(if token.kind == TokenKind::Eof {
                        self.previous_end()
                    } else {
                        token.span.start
                    }),
                    kind: TypeExprKind::Error,
                }
            }
        }
    }

    fn type_instantiation(&mut self) -> Vec<TypeArg> {
        self.bump();
        let args = self.type_args();
        self.expect(TokenKind::Greater, "type instantiation");
        args
    }

    fn type_args(&mut self) -> Vec<TypeArg> {
        let open = self.bump();
        let mut args = Vec::new();
        loop {
            if self.kind() == TokenKind::Greater {
                if !args.is_empty() {
                    let token = self.token();
                    self.error(token.span, "Expected type, got '>'".to_owned());
                }
                break;
            }
            let token = self.token();
            if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Ellipsis {
                let name = self.name("generic pack");
                self.bump();
                args.push(TypeArg::Pack(TypePack {
                    span: name.span,
                    types: Vec::new(),
                    tail: Some(PackTail::Generic(name)),
                }));
            } else if token.kind == TokenKind::Ellipsis {
                self.bump();
                let inner = self.type_expr();
                args.push(TypeArg::Pack(TypePack {
                    span: token.span.cover(inner.span),
                    types: Vec::new(),
                    tail: Some(PackTail::Variadic(Box::new(inner))),
                }));
            } else if token.kind == TokenKind::LeftParen {
                let pack = self.return_type();
                if pack.types.len() == 1 && pack.tail.is_none() {
                    args.push(TypeArg::Type(
                        pack.types.into_iter().next().expect("one type"),
                    ));
                } else {
                    args.push(TypeArg::Pack(pack));
                }
            } else {
                args.push(TypeArg::Type(self.type_expr()));
            }
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        self.expect_close(TokenKind::Greater, open);
        args
    }

    fn table_type_access(&mut self) -> Access {
        if self.kind() != TokenKind::Name || self.peek(1).kind == TokenKind::Colon {
            return Access::ReadWrite;
        }
        let access = match self.text(self.token()) {
            "read" => Access::Read,
            "write" => Access::Write,
            _ => return Access::ReadWrite,
        };
        self.bump();
        access
    }

    fn table_type(&mut self) -> TypeExpr {
        let open = self.bump();
        let mut props = Vec::new();
        let mut indexer = None;
        let mut access = self.table_type_access();
        let is_array = !matches!(self.kind(), TokenKind::RightBrace | TokenKind::LeftBracket)
            && !(self.kind() == TokenKind::Name && self.peek(1).kind == TokenKind::Colon);
        if is_array {
            let element = self.type_expr();
            self.expect_close(TokenKind::RightBrace, open);
            let span = Span::new(open.span.start, self.previous_end());
            let key = TypeExpr {
                span: element.span,
                kind: TypeExprKind::Reference {
                    prefix: None,
                    name: Name {
                        text: "number".to_owned(),
                        span: Span::empty(element.span.start),
                    },
                    args: Vec::new(),
                },
            };
            return TypeExpr {
                span,
                kind: TypeExprKind::Table {
                    props,
                    indexer: Some(Box::new((key, element))),
                },
            };
        }
        loop {
            match self.kind() {
                TokenKind::RightBrace => {
                    if access != Access::ReadWrite {
                        self.error(
                            self.token().span,
                            "Expected a type after the access modifier".to_owned(),
                        );
                    }
                    break;
                }
                TokenKind::LeftBracket => {
                    let bracket = self.bump();
                    if matches!(self.kind(), TokenKind::String | TokenKind::LongString)
                        && self.peek(1).kind == TokenKind::RightBracket
                    {
                        let token = self.bump();
                        let text = lexer::decode_string(self.text(token), token.kind);
                        self.bump();
                        self.expect(TokenKind::Colon, "table type");
                        let value = self.type_expr();
                        props.push(TableTypeProp {
                            name: Name {
                                text,
                                span: token.span,
                            },
                            value,
                            access,
                        });
                    } else {
                        let key = self.type_expr();
                        self.expect_close(TokenKind::RightBracket, bracket);
                        self.expect(TokenKind::Colon, "table type");
                        let value = self.type_expr();
                        if indexer.is_some() {
                            self.error(
                                bracket.span,
                                "Cannot have more than one table indexer".to_owned(),
                            );
                        }
                        indexer = Some(Box::new((key, value)));
                    }
                }
                TokenKind::Name => {
                    let name = self.name("table type field");
                    self.expect(TokenKind::Colon, "table type field");
                    let value = self.type_expr();
                    props.push(TableTypeProp {
                        name,
                        value,
                        access,
                    });
                }
                _ => {
                    let token = self.token();
                    self.error(
                        self.error_span(token),
                        format!("Expected a table type field, got {}", self.describe(token)),
                    );
                    break;
                }
            }
            if !self.eat(TokenKind::Comma) && !self.eat(TokenKind::Semicolon) {
                break;
            }
            access = self.table_type_access();
        }
        self.expect_close(TokenKind::RightBrace, open);
        TypeExpr {
            span: Span::new(open.span.start, self.previous_end()),
            kind: TypeExprKind::Table { props, indexer },
        }
    }

    fn function_type_params(
        &mut self,
        declaration: bool,
    ) -> (Vec<FunctionTypeParam>, Option<Box<TypeExpr>>, Option<Name>) {
        let mut params = Vec::new();
        let mut vararg = None;
        let mut vararg_pack = None;
        if self.kind() == TokenKind::RightParen {
            return (params, vararg, vararg_pack);
        }
        loop {
            let token = self.token();
            if token.kind == TokenKind::Ellipsis {
                self.bump();
                let colon = self.token();
                if self.eat(TokenKind::Colon) && !declaration {
                    self.error(
                        colon.span,
                        "A function type writes its variadic as `...T`, without a colon".to_owned(),
                    );
                }
                if self.kind() == TokenKind::Name && self.peek(1).kind == TokenKind::Ellipsis {
                    vararg_pack = Some(self.name("generic pack"));
                    self.bump();
                } else {
                    vararg = Some(Box::new(self.type_expr()));
                }
                break;
            }
            if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Ellipsis {
                vararg_pack = Some(self.name("generic pack"));
                self.bump();
                break;
            }
            let name = if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Colon {
                let name = self.name("parameter name");
                self.bump();
                Some(name)
            } else {
                None
            };
            if name.is_none()
                && token.kind == TokenKind::Name
                && self.text(token) == "self"
                && matches!(self.peek(1).kind, TokenKind::Comma | TokenKind::RightParen)
            {
                let name = self.name("parameter name");
                params.push(FunctionTypeParam {
                    value: TypeExpr {
                        span: name.span,
                        kind: TypeExprKind::Reference {
                            prefix: None,
                            name: Name {
                                text: "any".to_owned(),
                                span: name.span,
                            },
                            args: Vec::new(),
                        },
                    },
                    name: Some(name),
                });
            } else {
                let value = self.type_expr();
                params.push(FunctionTypeParam { name, value });
            }
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        (params, vararg, vararg_pack)
    }

    fn function_type(&mut self) -> TypeExpr {
        let start = self.token().span.start;
        let (generics, packs) = if self.kind() == TokenKind::Less {
            self.generic_list(false)
        } else {
            (Vec::new(), Vec::new())
        };
        let open = self.token();
        if !self.expect(TokenKind::LeftParen, "function type") {
            return TypeExpr {
                span: Span::new(start, self.previous_end()),
                kind: TypeExprKind::Error,
            };
        }
        let (params, vararg, vararg_pack) = self.function_type_params(false);
        self.expect_close(TokenKind::RightParen, open);
        let is_function =
            self.kind() == TokenKind::Arrow || !generics.is_empty() || !packs.is_empty();
        if !is_function {
            if params.len() == 1
                && vararg.is_none()
                && vararg_pack.is_none()
                && params[0].name.is_none()
            {
                let inner = params.into_iter().next().expect("one param").value;
                return TypeExpr {
                    span: Span::new(start, self.previous_end()),
                    kind: TypeExprKind::Paren(Box::new(inner)),
                };
            }
            let token = self.token();
            self.error(
                self.error_span(token),
                format!(
                    "Expected '->' after a type list, got {}",
                    self.describe(token)
                ),
            );
        }
        let returns = if self.eat(TokenKind::Arrow) {
            self.return_type()
        } else {
            TypePack {
                span: Span::empty(self.previous_end()),
                types: Vec::new(),
                tail: None,
            }
        };
        TypeExpr {
            span: Span::new(start, self.previous_end()),
            kind: TypeExprKind::Function {
                generics,
                packs,
                params,
                vararg,
                vararg_pack,
                returns,
            },
        }
    }

    fn return_type(&mut self) -> TypePack {
        let token = self.token();
        match token.kind {
            TokenKind::Ellipsis => {
                self.bump();
                let inner = self.type_expr();
                TypePack {
                    span: token.span.cover(inner.span),
                    types: Vec::new(),
                    tail: Some(PackTail::Variadic(Box::new(inner))),
                }
            }
            TokenKind::Name if self.peek(1).kind == TokenKind::Ellipsis => {
                let name = self.name("generic pack");
                self.bump();
                TypePack {
                    span: Span::new(token.span.start, self.previous_end()),
                    types: Vec::new(),
                    tail: Some(PackTail::Generic(name)),
                }
            }
            TokenKind::LeftParen => {
                let pack = self.type_pack_or_type();
                if self.kind() == TokenKind::Arrow {
                    self.bump();
                    let returns = self.return_type();
                    let span = Span::new(token.span.start, self.previous_end());
                    let mut params: Vec<FunctionTypeParam> = pack
                        .types
                        .into_iter()
                        .map(|value| FunctionTypeParam { name: None, value })
                        .collect();
                    let mut vararg = None;
                    let mut vararg_pack = None;
                    match pack.tail {
                        Some(PackTail::Variadic(inner)) => vararg = Some(inner),
                        Some(PackTail::Generic(name)) => vararg_pack = Some(name),
                        None => {}
                    }
                    params.shrink_to_fit();
                    return TypePack {
                        span,
                        types: vec![TypeExpr {
                            span,
                            kind: TypeExprKind::Function {
                                generics: Vec::new(),
                                packs: Vec::new(),
                                params,
                                vararg,
                                vararg_pack,
                                returns,
                            },
                        }],
                        tail: None,
                    };
                }
                let mut pack = pack;
                if matches!(
                    self.kind(),
                    TokenKind::Question | TokenKind::Pipe | TokenKind::Ampersand
                ) && pack.types.len() == 1
                    && pack.tail.is_none()
                {
                    let inner = pack.types.pop().expect("one type");
                    let mut ty = TypeExpr {
                        span: pack.span,
                        kind: TypeExprKind::Paren(Box::new(inner)),
                    };
                    while self.kind() == TokenKind::Question {
                        let mark = self.bump();
                        ty = TypeExpr {
                            span: ty.span.cover(mark.span),
                            kind: TypeExprKind::Optional(Box::new(ty)),
                        };
                    }
                    if matches!(self.kind(), TokenKind::Pipe | TokenKind::Ampersand) {
                        let union = self.kind() == TokenKind::Pipe;
                        let types = self.type_operands(ty, union);
                        let span = Span::new(token.span.start, self.previous_end());
                        ty = TypeExpr {
                            span,
                            kind: if union {
                                TypeExprKind::Union(types)
                            } else {
                                TypeExprKind::Intersection(types)
                            },
                        };
                    }
                    return TypePack {
                        span: ty.span,
                        types: vec![ty],
                        tail: None,
                    };
                }
                pack
            }
            _ => {
                let ty = self.type_expr();
                TypePack {
                    span: ty.span,
                    types: vec![ty],
                    tail: None,
                }
            }
        }
    }

    fn type_pack_or_type(&mut self) -> TypePack {
        let open = self.bump();
        let mut types = Vec::new();
        let mut tail = None;
        let mut named = None;
        if self.kind() != TokenKind::RightParen {
            loop {
                let token = self.token();
                if token.kind == TokenKind::Ellipsis {
                    self.bump();
                    tail = Some(PackTail::Variadic(Box::new(self.type_expr())));
                    break;
                }
                if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Ellipsis {
                    let name = self.name("generic pack");
                    self.bump();
                    tail = Some(PackTail::Generic(name));
                    break;
                }
                if token.kind == TokenKind::Name && self.peek(1).kind == TokenKind::Colon {
                    named.get_or_insert(token.span);
                    self.bump();
                    self.bump();
                }
                types.push(self.type_expr());
                if !self.eat(TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect_close(TokenKind::RightParen, open);
        if let Some(span) = named
            && self.kind() != TokenKind::Arrow
        {
            self.error(
                span,
                "Only a function type's parameters are named; a type list is not".to_owned(),
            );
        }
        TypePack {
            span: Span::new(open.span.start, self.previous_end()),
            types,
            tail,
        }
    }
}

const PIPE_PRIORITY: u8 = 4;

fn starts_try(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Name
            | TokenKind::Number
            | TokenKind::Ellipsis
            | TokenKind::Nil
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Function
            | TokenKind::Not
            | TokenKind::If
    )
}

fn continues_expression(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::LeftParen
            | TokenKind::Dot
            | TokenKind::Colon
            | TokenKind::LeftBracket
            | TokenKind::Assign
            | TokenKind::Comma
            | TokenKind::String
            | TokenKind::LeftBrace
            | TokenKind::PlusAssign
            | TokenKind::MinusAssign
            | TokenKind::StarAssign
            | TokenKind::SlashAssign
            | TokenKind::ConcatAssign
    )
}

#[cfg(test)]
mod tests;
