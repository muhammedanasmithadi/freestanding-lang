//! Recursive descent parser for Flint.
//!
//! The grammar follows TypeScript's surface shape, restricted to the core we
//! want. There is no assignment expression, because Flint values are immutable.

use std::fmt;

use flint_lexer::{Pos, Tok, Token};

use crate::ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub pos: Pos,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pos, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Binary operator precedence. Higher binds tighter.
///
/// The equality operators bind looser than the relational ones, which is the
/// order the specification's table gives and the order every language with
/// this shape uses: in `a == b < c` the comparison binds first and the
/// equality reads its answer. The operators at one level associate left.
fn binary_op(kind: Tok) -> Option<(BinOp, u8)> {
    Some(match kind {
        Tok::EqEq => (BinOp::Eq, 0),
        Tok::BangEq => (BinOp::NotEq, 0),
        Tok::Lt => (BinOp::Lt, 1),
        Tok::LtEq => (BinOp::LtEq, 1),
        Tok::Gt => (BinOp::Gt, 1),
        Tok::GtEq => (BinOp::GtEq, 1),
        Tok::Plus => (BinOp::Add, 2),
        Tok::Minus => (BinOp::Sub, 2),
        Tok::Star => (BinOp::Mul, 3),
        Tok::Slash => (BinOp::Div, 3),
        Tok::Percent => (BinOp::Rem, 3),
        _ => return None,
    })
}

/// Read the value carried by an integer token.
///
/// Decimal text is read in base ten. Hexadecimal text is read in base sixteen
/// and then checked against the signed 64-bit range, so `0x7fffffffffffffff` is
/// the largest literal and `0x8000000000000000` is refused.
fn integer_value(text: &str) -> Option<i64> {
    if let Some(digits) = text.strip_prefix("0x") {
        let value = u64::from_str_radix(digits, 16).ok()?;
        i64::try_from(value).ok()
    } else {
        text.parse::<i64>().ok()
    }
}

pub struct Parser {
    tokens: Vec<Token>,
    idx: usize,
}

/// Parse a token stream into a program.
pub fn parse(tokens: Vec<Token>) -> Result<Program, ParseError> {
    let mut parser = Parser { tokens, idx: 0 };
    parser.parse_program()
}

impl Parser {
    fn peek(&self) -> Tok {
        self.tokens[self.idx].kind
    }

    fn peek_token(&self) -> &Token {
        &self.tokens[self.idx]
    }

    fn at(&self, kind: Tok) -> bool {
        self.peek() == kind
    }

    fn bump(&mut self) -> Token {
        let token = self.tokens[self.idx].clone();
        if self.idx < self.tokens.len() - 1 {
            self.idx += 1;
        }
        token
    }

    fn error<T>(&self, message: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError {
            pos: self.peek_token().pos,
            message: message.into(),
        })
    }

    fn expect(&mut self, kind: Tok, what: &str) -> Result<Token, ParseError> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            self.error(format!(
                "expected {what}, found '{}'",
                self.peek_token().text
            ))
        }
    }

    fn expect_ident(&mut self) -> Result<(String, Pos), ParseError> {
        let token = self.peek_token().clone();
        if self.at(Tok::Ident) {
            self.bump();
            Ok((token.text, token.pos))
        } else {
            self.error(format!("expected a name, found '{}'", token.text))
        }
    }

    fn parse_program(&mut self) -> Result<Program, ParseError> {
        let mut stmts = Vec::new();
        while !self.at(Tok::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        Ok(Program {
            stmts,
            comments: Vec::new(),
        })
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ParseError> {
        match self.peek() {
            Tok::Assert => self.parse_assert(),
            Tok::Let => self.parse_let(),
            Tok::Use => self.parse_use(),
            Tok::Type => self.parse_type_alias(),
            Tok::Fn => self.parse_fn_decl(),
            Tok::Return => self.parse_return(),
            Tok::For => self.parse_for(),
            Tok::While => self.parse_while(),
            _ => {
                let expr = self.parse_expr()?;
                // A trailing semicolon may be omitted at the end of a block.
                if self.at(Tok::Semi) {
                    self.bump();
                } else if !self.at(Tok::RBrace) {
                    return self.error(format!("expected ';', found '{}'", self.peek_token().text));
                }
                Ok(Stmt::Expr(expr))
            }
        }
    }

    /// "use "path";" declares that this file's declarations use another
    /// file's. The path is a string literal, and the used file's statements are
    /// laid out before this file's own.
    fn parse_use(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let token = self.peek_token().clone();
        if !matches!(token.kind, Tok::Str) {
            return self.error(format!("expected a file path, found '{}'", token.text));
        }
        self.bump();
        self.expect(Tok::Semi, "';'")?;
        Ok(Stmt::Use {
            path: token.text,
            pos,
        })
    }

    /// "assert cond, message;" checks a program about itself, and a message
    /// travels with the failure so a failing one says what it expected.
    fn parse_assert(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let cond = self.parse_expr()?;
        self.expect(Tok::Comma, "','")?;
        let message = self.parse_expr()?;
        self.expect(Tok::Semi, "';'")?;
        Ok(Stmt::Assert {
            cond: Box::new(cond),
            message: Box::new(message),
            pos,
        })
    }

    fn parse_let(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        // `let Some(x) = init else { ... };` reads a payload and leaves through
        // the block when there is none. The pattern is the one word `Some` with
        // the name the payload is bound to.
        if self.at(Tok::Some) {
            self.bump();
            self.expect(Tok::LParen, "'('")?;
            let (name, _) = self.expect_ident()?;
            self.expect(Tok::RParen, "')'")?;
            self.expect(Tok::Eq, "'='")?;
            let init = self.parse_expr()?;
            self.expect(Tok::Else, "'else'")?;
            let (otherwise, _) = self.parse_block_stmts()?;
            self.expect(Tok::Semi, "';'")?;
            return Ok(Stmt::LetSome {
                name,
                init,
                otherwise,
                pos,
            });
        }
        let (name, _) = self.expect_ident()?;
        let ty = if self.at(Tok::Colon) {
            self.bump();
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(Tok::Eq, "'='")?;
        let init = self.parse_expr()?;
        self.expect(Tok::Semi, "';'")?;
        Ok(Stmt::Let {
            name,
            ty,
            init,
            pos,
        })
    }

    /// The statements of a block, with its position.
    fn parse_block_stmts(&mut self) -> Result<(Vec<Stmt>, Pos), ParseError> {
        let pos = self.expect(Tok::LBrace, "'{'")?.pos;
        let mut stmts = Vec::new();
        loop {
            if self.at(Tok::RBrace) {
                break;
            }
            if self.at(Tok::Eof) {
                return self.error("expected '}', found end of file");
            }
            stmts.push(self.parse_stmt()?);
        }
        self.bump();
        Ok((stmts, pos))
    }

    fn parse_type_alias(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let (name, _) = self.expect_ident()?;
        self.expect(Tok::Eq, "'='")?;
        let ty = self.parse_type()?;
        self.expect(Tok::Semi, "';'")?;
        Ok(Stmt::TypeAlias { name, ty, pos })
    }

    fn parse_fn_decl(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let (name, _) = self.expect_ident()?;
        let params = self.parse_param_list(false)?;
        let ret = if self.at(Tok::Colon) {
            self.bump();
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        Ok(Stmt::FnDecl {
            name,
            params,
            ret,
            body: Box::new(body),
            pos,
        })
    }

    /// `for name in from..to { body }`.
    ///
    /// The range is exclusive at the top, so `0..3` is three passes. The
    /// counter is read-only inside the body, because the language has no
    /// assignment.
    /// A loop that runs while a condition holds.
    ///
    /// The condition is an expression and the body is a block, which is the whole
    /// grammar: no counter, no bounds, and nothing the program can write. The
    /// statement's semicolon is optional exactly as a for's is, because a while
    /// ends in its own closing brace.
    fn parse_while(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let cond = self.parse_expr()?;
        let body = self.parse_block()?;
        if self.at(Tok::Semi) {
            self.bump();
        }
        Ok(Stmt::While {
            cond: Box::new(cond),
            body: Box::new(body),
            pos,
        })
    }

    fn parse_for(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        let (name, _) = self.expect_ident()?;
        if !self.at(Tok::In) {
            return self.error(format!(
                "expected 'in' after the loop name, found '{}'",
                self.peek_token().text
            ));
        }
        self.bump();
        let from = self.parse_expr()?;
        if !self.at(Tok::DotDot) {
            return self.error(format!(
                "expected '..' after the lower bound, found '{}'",
                self.peek_token().text
            ));
        }
        self.bump();
        let to = self.parse_expr()?;
        let body = self.parse_block()?;
        // A for statement ends in its own closing brace, so its semicolon is
        // optional. One that follows a statement is required, and the parser
        // reads the same rule the printer writes.
        if self.at(Tok::Semi) {
            self.bump();
        }
        Ok(Stmt::For {
            name,
            from: Box::new(from),
            to: Box::new(to),
            body: Box::new(body),
            pos,
        })
    }

    /// A block of values, written with brackets and separated by commas.
    fn parse_array_literal(&mut self) -> Result<Expr, ParseError> {
        let pos = self.bump().pos;
        let mut elements = Vec::new();
        if !self.at(Tok::RBracket) {
            loop {
                elements.push(self.parse_expr()?);
                if self.at(Tok::Comma) {
                    self.bump();
                    if self.at(Tok::RBracket) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(Tok::RBracket, "']'")?;
        Ok(Expr::Array { elements, pos })
    }

    fn parse_return(&mut self) -> Result<Stmt, ParseError> {
        let pos = self.bump().pos;
        // `return;` is the unit path, so a return with no expression is a
        // statement rather than an error.
        let value = if self.at(Tok::Semi) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(Tok::Semi, "';'")?;
        Ok(Stmt::Return { value, pos })
    }

    fn parse_param_list(&mut self, allow_unnamed: bool) -> Result<Vec<Param>, ParseError> {
        self.expect(Tok::LParen, "'('")?;
        let mut params = Vec::new();
        if !self.at(Tok::RParen) {
            loop {
                // A named parameter is `name: type`. An unnamed one is a bare
                // type, which only a function type may use.
                let named = self.at(Tok::Ident) && self.tokens[self.idx + 1].kind == Tok::Colon;
                let (name, pos) = if named {
                    let (name, pos) = self.expect_ident()?;
                    self.expect(Tok::Colon, "':'")?;
                    (Some(name), pos)
                } else if allow_unnamed {
                    (None, self.peek_token().pos)
                } else {
                    return self.error("expected a parameter name before ':'");
                };
                let ty = self.parse_type()?;
                params.push(Param { name, ty, pos });
                if self.at(Tok::Comma) {
                    self.bump();
                    continue;
                }
                break;
            }
        }
        self.expect(Tok::RParen, "')'")?;
        Ok(params)
    }

    fn parse_type(&mut self) -> Result<TypeExpr, ParseError> {
        match self.peek() {
            Tok::LBracket => {
                let pos = self.bump().pos;
                let inner = self.parse_type()?;
                self.expect(Tok::RBracket, "']'")?;
                Ok(TypeExpr::Array {
                    inner: Box::new(inner),
                    pos,
                })
            }
            Tok::Ident => {
                let (name, pos) = self.expect_ident()?;
                // The option type names what it holds, so a parenthesised
                // parameter after the name is the inner type.
                if name == "Option" && self.at(Tok::LParen) {
                    self.bump();
                    let inner = self.parse_type()?;
                    self.expect(Tok::RParen, "')'")?;
                    return Ok(TypeExpr::Option {
                        inner: Box::new(inner),
                        pos,
                    });
                }
                // The accumulator names what its elements hold, so it spells
                // its inner type the same way the option does. A name with no
                // parenthesis after it is an ordinary alias name, so a program
                // that spells `transient` on its own means what it wrote.
                if name == "transient" && self.at(Tok::LParen) {
                    self.bump();
                    let inner = self.parse_type()?;
                    self.expect(Tok::RParen, "')'")?;
                    return Ok(TypeExpr::Transient {
                        inner: Box::new(inner),
                        pos,
                    });
                }
                Ok(TypeExpr::Name { name, pos })
            }
            Tok::LBrace => {
                let pos = self.bump().pos;
                let mut fields = Vec::new();
                if !self.at(Tok::RBrace) {
                    loop {
                        let (name, field_pos) = self.expect_ident()?;
                        self.expect(Tok::Colon, "':'")?;
                        let ty = self.parse_type()?;
                        fields.push(RecordField {
                            name,
                            ty,
                            pos: field_pos,
                        });
                        if self.at(Tok::Comma) {
                            self.bump();
                            if self.at(Tok::RBrace) {
                                break;
                            }
                            continue;
                        }
                        break;
                    }
                }
                self.expect(Tok::RBrace, "'}'")?;
                Ok(TypeExpr::Record { fields, pos })
            }
            Tok::LParen => {
                let pos = self.peek_token().pos;
                let params = self.parse_param_list(true)?;
                self.expect(Tok::Arrow, "'=>'")?;
                let ret = self.parse_type()?;
                Ok(TypeExpr::Fn {
                    params,
                    ret: Some(Box::new(ret)),
                    pos,
                })
            }
            _ => self.error(format!(
                "expected a type, found '{}'",
                self.peek_token().text
            )),
        }
    }

    fn parse_block(&mut self) -> Result<Expr, ParseError> {
        let pos = self.expect(Tok::LBrace, "'{'")?.pos;
        let mut stmts = Vec::new();
        loop {
            if self.at(Tok::RBrace) {
                break;
            }
            if self.at(Tok::Eof) {
                return self.error("expected '}', found end of file");
            }
            stmts.push(self.parse_stmt()?);
        }
        self.bump();
        Ok(Expr::Block { stmts, pos })
    }

    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        self.parse_binary(0)
    }

    fn parse_binary(&mut self, min_prec: u8) -> Result<Expr, ParseError> {
        let mut lhs = self.parse_unary()?;
        while let Some((op, prec)) = binary_op(self.peek()) {
            if prec < min_prec {
                break;
            }
            let pos = self.bump().pos;
            let rhs = self.parse_binary(prec + 1)?;
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                pos,
            };
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        match self.peek() {
            Tok::Minus => {
                let pos = self.bump().pos;
                let operand = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnOp::Neg,
                    operand: Box::new(operand),
                    pos,
                })
            }
            Tok::Bang => {
                let pos = self.bump().pos;
                let operand = self.parse_unary()?;
                Ok(Expr::Unary {
                    op: UnOp::Not,
                    operand: Box::new(operand),
                    pos,
                })
            }
            _ => self.parse_postfix(),
        }
    }

    fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.parse_primary()?;
        while self.at(Tok::LParen) || self.at(Tok::Dot) || self.at(Tok::LBracket) {
            if self.at(Tok::Dot) {
                let pos = self.bump().pos;
                let token = self.peek_token().clone();
                if !self.at(Tok::Ident) {
                    return self.error(format!("expected a field name, found '{}'", token.text));
                }
                self.bump();
                expr = Expr::FieldAccess {
                    object: Box::new(expr),
                    name: token.text,
                    pos,
                };
                continue;
            }
            if self.at(Tok::LBracket) {
                let pos = self.bump().pos;
                let index = self.parse_expr()?;
                self.expect(Tok::RBracket, "']'")?;
                expr = Expr::Index {
                    object: Box::new(expr),
                    index: Box::new(index),
                    pos,
                };
                continue;
            }
            let pos = self.bump().pos;
            let mut args = Vec::new();
            if !self.at(Tok::RParen) {
                loop {
                    args.push(self.parse_expr()?);
                    if self.at(Tok::Comma) {
                        self.bump();
                        continue;
                    }
                    break;
                }
            }
            self.expect(Tok::RParen, "')'")?;
            expr = Expr::Call {
                callee: Box::new(expr),
                args,
                pos,
            };
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let token = self.peek_token().clone();
        match token.kind {
            Tok::Float => {
                let token = self.peek_token().clone();
                self.bump();
                Ok(Expr::Float {
                    text: token.text,
                    pos: token.pos,
                })
            }
            Tok::Int => {
                self.bump();
                match integer_value(&token.text) {
                    Some(value) => Ok(Expr::Int {
                        value,
                        pos: token.pos,
                    }),
                    None => Err(ParseError {
                        pos: token.pos,
                        message: format!(
                            "integer literal '{}' does not fit in 64 bits",
                            token.text
                        ),
                    }),
                }
            }
            Tok::Str => {
                self.bump();
                Ok(Expr::Str {
                    value: token.text,
                    pos: token.pos,
                })
            }
            Tok::None => {
                let pos = self.bump().pos;
                Ok(Expr::None { pos })
            }
            Tok::Some => {
                let pos = self.bump().pos;
                self.expect(Tok::LParen, "'('")?;
                let value = self.parse_expr()?;
                self.expect(Tok::RParen, "')'")?;
                Ok(Expr::Some {
                    value: Box::new(value),
                    pos,
                })
            }
            Tok::Match => self.parse_match(),
            Tok::True => {
                self.bump();
                Ok(Expr::Bool {
                    value: true,
                    pos: token.pos,
                })
            }
            Tok::False => {
                self.bump();
                Ok(Expr::Bool {
                    value: false,
                    pos: token.pos,
                })
            }
            Tok::Ident => {
                self.bump();
                Ok(Expr::Var {
                    name: token.text,
                    pos: token.pos,
                })
            }
            Tok::LParen => {
                self.bump();
                let inner = self.parse_expr()?;
                self.expect(Tok::RParen, "')'")?;
                Ok(inner)
            }
            Tok::LBracket => self.parse_array_literal(),
            Tok::LBrace => self.parse_record(),
            Tok::If => self.parse_if(),
            _ => self.error(format!("expected an expression, found '{}'", token.text)),
        }
    }

    fn parse_record(&mut self) -> Result<Expr, ParseError> {
        let pos = self.bump().pos;
        let mut fields = Vec::new();
        // A spread names the record the unnamed fields come from. It is allowed
        // at most once, because two bases would leave the order of the fields
        // undecided, and a literal that names a field wins over whatever the
        // base holds for it.
        let mut spread: Option<Expr> = None;
        if !self.at(Tok::RBrace) {
            loop {
                if self.at(Tok::DotDot) {
                    let where_ = self.bump().pos;
                    if spread.is_some() {
                        return self.error(
                            "a record literal spreads one base, and this is the second".to_string(),
                        );
                    }
                    spread = Some(self.parse_expr()?);
                    let _ = where_;
                    if self.at(Tok::Comma) {
                        self.bump();
                        if self.at(Tok::RBrace) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
                let (name, field_pos) = self.expect_ident()?;
                self.expect(Tok::Colon, "':'")?;
                let value = self.parse_expr()?;
                fields.push(Field {
                    name,
                    value,
                    pos: field_pos,
                });
                if self.at(Tok::Comma) {
                    self.bump();
                    if self.at(Tok::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(Tok::RBrace, "'}'")?;
        Ok(Expr::Record {
            fields,
            spread: spread.map(Box::new),
            pos,
        })
    }

    /// `match subject { None => body, Some(name) => body }`.
    ///
    /// Both arms are required, so the check is exhaustive by construction. The
    /// absent arm binds nothing, because there is nothing to bind.
    fn parse_match(&mut self) -> Result<Expr, ParseError> {
        let pos = self.bump().pos;
        let subject = self.parse_expr()?;
        self.expect(Tok::LBrace, "'{'")?;
        let mut arms = Vec::new();
        if !self.at(Tok::RBrace) {
            loop {
                let arm_pos = self.expect_arm_head()?;
                self.expect(Tok::Arrow, "'=>'")?;
                // An arm body is an expression, but a brace may open a record
                // literal or a block of statements. The two are told apart by
                // what follows the brace: a field name and a colon open a
                // record, anything else opens a block.
                let body = if self.at(Tok::LBrace) && self.looks_like_record() {
                    self.parse_expr()?
                } else if self.at(Tok::LBrace) {
                    self.parse_block()?
                } else {
                    self.parse_expr()?
                };
                arms.push(Arm {
                    binding: arm_pos.0,
                    body: Box::new(body),
                    pos: arm_pos.1,
                });
                if self.at(Tok::Comma) {
                    self.bump();
                    // A trailing comma is allowed, so the loop ends when the
                    // closing brace follows the comma.
                    if self.at(Tok::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(Tok::RBrace, "'}'")?;
        Ok(Expr::Match {
            subject: Box::new(subject),
            arms,
            pos,
        })
    }

    /// True when the brace ahead opens a record literal rather than a block.
    ///
    /// A record opens with a name and a colon. Anything else, including an empty
    /// brace, opens a block.
    fn looks_like_record(&self) -> bool {
        if !self.at(Tok::LBrace) {
            return false;
        }
        let mut at = self.idx + 1;
        if !matches!(
            self.tokens.get(at).map(|token| token.kind),
            Some(Tok::Ident)
        ) {
            return false;
        }
        at += 1;
        matches!(
            self.tokens.get(at).map(|token| token.kind),
            Some(Tok::Colon)
        )
    }

    /// The pattern at the head of a match arm, plus the name it binds.
    fn expect_arm_head(&mut self) -> Result<(String, Pos), ParseError> {
        if self.at(Tok::None) {
            let pos = self.bump().pos;
            return Ok((String::new(), pos));
        }
        if self.at(Tok::Some) {
            let start = self.bump().pos;
            self.expect(Tok::LParen, "'('")?;
            let (name, _) = self.expect_ident()?;
            self.expect(Tok::RParen, "')'")?;
            return Ok((name, start));
        }
        self.error(format!(
            "expected 'None' or 'Some(name)' at the head of an arm, found '{}'",
            self.peek_token().text
        ))
    }

    fn parse_if(&mut self) -> Result<Expr, ParseError> {
        let pos = self.bump().pos;
        let cond = self.parse_expr()?;
        let then_branch = Box::new(self.parse_block()?);
        let else_branch = if self.at(Tok::Else) {
            self.bump();
            if self.at(Tok::If) {
                Some(Box::new(self.parse_if()?))
            } else {
                Some(Box::new(self.parse_block()?))
            }
        } else {
            None
        };
        Ok(Expr::If {
            cond: Box::new(cond),
            then_branch,
            else_branch,
            pos,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flint_lexer::tokenize;

    fn parse_src(src: &str) -> Result<Program, ParseError> {
        parse(tokenize(src).expect("lexes"))
    }

    fn int_value(src: &str) -> i64 {
        let program = parse_src(&format!("let x = {src};")).expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        let Expr::Int { value, .. } = init else {
            panic!("expected an integer");
        };
        *value
    }

    #[test]
    fn parses_equality_as_a_binary_operator() {
        // `=` is the binding operator, so it must never parse as equality.
        // Only `==` is.
        let program = parse_src("let flag = n == 0;").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        assert!(matches!(init, Expr::Binary { op: BinOp::Eq, .. }));
    }

    #[test]
    fn parses_not_equal_and_comparisons() {
        let program =
            parse_src("let flag = a != b == c < d == e <= f == g > h == i >= j;").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        assert!(matches!(init, Expr::Binary { .. }));
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let program = parse_src("let x = 1 + 2 * 3;").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        match init {
            Expr::Binary {
                op: BinOp::Add,
                rhs,
                ..
            } => assert!(matches!(**rhs, Expr::Binary { op: BinOp::Mul, .. })),
            other => panic!("expected an addition, got {other:?}"),
        }
    }

    #[test]
    fn parses_a_record_literal() {
        let program = parse_src("let p = { x: 1, y: 2 };").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        let Expr::Record { fields, .. } = init else {
            panic!("expected a record");
        };
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].name, "x");
        assert_eq!(fields[1].name, "y");
    }

    #[test]
    fn parses_a_function_declaration() {
        let program = parse_src("fn add(a: int, b: int): int { return a + b; }").expect("parses");
        let Stmt::FnDecl {
            name, params, ret, ..
        } = &program.stmts[0]
        else {
            panic!("expected a function declaration");
        };
        assert_eq!(name, "add");
        assert_eq!(params.len(), 2);
        assert!(matches!(ret, Some(TypeExpr::Name { name, .. }) if name == "int"));
    }

    #[test]
    fn parses_if_as_an_expression() {
        let program = parse_src("let x = if true { 1 } else { 2 };").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        assert!(matches!(init, Expr::If { .. }));
    }

    #[test]
    fn parses_a_type_alias() {
        let program = parse_src("type Point = { x: int, y: int };").expect("parses");
        let Stmt::TypeAlias { name, ty, .. } = &program.stmts[0] else {
            panic!("expected a type alias");
        };
        assert_eq!(name, "Point");
        assert!(matches!(ty, TypeExpr::Record { fields, .. } if fields.len() == 2));
    }

    #[test]
    fn parses_a_function_type_with_unnamed_parameters() {
        let program = parse_src("type Again = (int, bool) => string;").expect("parses");
        let Stmt::TypeAlias { ty, .. } = &program.stmts[0] else {
            panic!("expected a type alias");
        };
        let TypeExpr::Fn { params, ret, .. } = ty else {
            panic!("expected a function type");
        };
        assert_eq!(params.len(), 2);
        assert!(params[0].name.is_none());
        assert!(ret.is_some());
    }

    #[test]
    fn rejects_an_unnamed_parameter_in_a_declaration() {
        // A declaration needs names, so the parameters bind in the body.
        let err = parse_src("fn f(int): int { return 1; }").expect_err("must fail");
        assert!(err.message.contains("parameter name"), "{}", err.message);
    }

    #[test]
    fn reports_a_missing_semicolon_with_a_position() {
        let err = parse_src("let x = 1\nlet y = 2;").expect_err("must fail");
        assert_eq!(err.pos.line, 2);
        assert!(err.message.contains("expected ';'"), "{}", err.message);
    }

    #[test]
    fn reports_an_unclosed_brace() {
        let err = parse_src("fn f() { let x = 1;").expect_err("must fail");
        assert!(err.message.contains("expected '}'"), "{}", err.message);
    }

    #[test]
    fn rejects_an_unknown_start_of_statement() {
        let err = parse_src("let = 1;").expect_err("must fail");
        assert!(err.message.contains("expected a name"), "{}", err.message);
    }

    #[test]
    fn parses_field_access() {
        let program = parse_src("let x = p.x;").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        assert!(matches!(
            init,
            Expr::FieldAccess { ref name, .. } if name == "x"
        ));
    }

    #[test]
    fn allows_a_block_to_drop_its_last_semicolon() {
        let program = parse_src("let x = if true { 1 } else { 2 };").expect("parses");
        assert_eq!(
            crate::print::print_program(&program),
            "let x = if (true) { 1 } else { 2 };\n"
        );
    }

    #[test]
    fn still_requires_a_semicolon_at_the_top_level() {
        let err = parse_src("let x = 1").expect_err("must fail");
        assert!(err.message.contains("expected ';'"), "{}", err.message);
    }

    #[test]
    fn parses_decimal_and_hexadecimal_integer_values() {
        assert_eq!(int_value("0"), 0);
        assert_eq!(int_value("0x0"), 0);
        assert_eq!(int_value("0x10"), 16);
        assert_eq!(int_value("0xff"), 255);
        assert_eq!(int_value("0xFF"), 255);
        assert_eq!(int_value("0x7fffffffffffffff"), i64::MAX);
    }

    #[test]
    fn rejects_a_hexadecimal_integer_that_does_not_fit() {
        let err = parse_src("let x = 0x8000000000000000;").expect_err("must fail");
        assert_eq!(err.pos.col, 9);
        assert_eq!(
            err.message,
            "integer literal '0x8000000000000000' does not fit in 64 bits"
        );

        let decimal = parse_src("let x = 9223372036854775808;").expect_err("must fail");
        assert_eq!(
            decimal.message,
            "integer literal '9223372036854775808' does not fit in 64 bits"
        );
    }

    #[test]
    fn parses_arithmetic_with_a_hexadecimal_integer() {
        let program = parse_src("let x = 0x10 + 1;").expect("parses");
        let Stmt::Let { init, .. } = &program.stmts[0] else {
            panic!("expected a let statement");
        };
        let Expr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } = init
        else {
            panic!("expected an addition");
        };
        assert!(matches!(**lhs, Expr::Int { value: 16, .. }));
        assert!(matches!(**rhs, Expr::Int { value: 1, .. }));
    }
}
