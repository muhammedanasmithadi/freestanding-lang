//! The Flint abstract syntax tree.
//!
//! Flint values are immutable. There is no assignment expression. A binding is
//! created once by `let` and never changes, which is what lets the language use
//! arenas instead of a collector.

use flint_lexer::Pos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Eq => "==",
            BinOp::NotEq => "!=",
            BinOp::Lt => "<",
            BinOp::LtEq => "<=",
            BinOp::Gt => ">",
            BinOp::GtEq => ">=",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

impl UnOp {
    pub fn symbol(self) -> &'static str {
        match self {
            UnOp::Neg => "-",
            UnOp::Not => "!",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub value: Expr,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// `None` inside a function type, where a parameter carries no name.
    pub name: Option<String>,
    pub ty: TypeExpr,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecordField {
    pub name: String,
    pub ty: TypeExpr,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    /// The type of an accumulator a program fills one value at a time and
    /// then freezes into an ordinary block, with the type each element holds.
    Transient {
        inner: Box<TypeExpr>,
        pos: Pos,
    },
    /// The type of a block of values, with the type each one holds.
    Array {
        inner: Box<TypeExpr>,
        pos: Pos,
    },
    /// The type of a value that may be absent, with the type it holds.
    Option {
        inner: Box<TypeExpr>,
        pos: Pos,
    },
    Name {
        name: String,
        pos: Pos,
    },
    Record {
        fields: Vec<RecordField>,
        pos: Pos,
    },
    Fn {
        params: Vec<Param>,
        ret: Option<Box<TypeExpr>>,
        pos: Pos,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// A floating-point number, held as the text it was written with so the
    /// printer reproduces it exactly.
    Float {
        text: String,
        pos: Pos,
    },
    Int {
        value: i64,
        pos: Pos,
    },
    Bool {
        value: bool,
        pos: Pos,
    },
    /// An absent value. It carries no payload, so nothing can read one.
    None {
        pos: Pos,
    },
    /// A present value. The payload is the only thing inside, and it is typed
    /// the same way the option's inner type is.
    Some {
        value: Box<Expr>,
        pos: Pos,
    },
    /// A branch on which variant an option holds. Two arms, no default, so the
    /// check is exhaustive by construction.
    Match {
        subject: Box<Expr>,
        arms: Vec<Arm>,
        pos: Pos,
    },
    Str {
        value: String,
        pos: Pos,
    },
    Var {
        name: String,
        pos: Pos,
    },
    Unary {
        op: UnOp,
        operand: Box<Expr>,
        pos: Pos,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        pos: Pos,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
        pos: Pos,
    },
    /// One element of a block. The index is checked against the block length
    /// before the load, so a read outside the block stops the program.
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
        pos: Pos,
    },
    /// A block of values, built from its elements.
    Array {
        elements: Vec<Expr>,
        pos: Pos,
    },
    FieldAccess {
        object: Box<Expr>,
        name: String,
        pos: Pos,
    },
    Record {
        fields: Vec<Field>,
        /// The record the rest of the fields come from, written "..expr" and
        /// allowed at most once. Every field it holds and the literal does not
        /// name is copied, and a field the literal names wins over it.
        spread: Option<Box<Expr>>,
        pos: Pos,
    },
    If {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Option<Box<Expr>>,
        pos: Pos,
    },
    Block {
        stmts: Vec<Stmt>,
        pos: Pos,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    /// A check a program makes about itself, with a message that travels with
    /// the failure.
    Assert {
        cond: Box<Expr>,
        message: Box<Expr>,
        pos: Pos,
    },
    /// A file whose declarations this file's declarations use. The path is
    /// resolved relative to the file that writes it, and the used file's
    /// statements are laid out before this file's own.
    Use {
        path: String,
        pos: Pos,
    },
    Let {
        name: String,
        ty: Option<TypeExpr>,
        init: Expr,
        pos: Pos,
    },
    TypeAlias {
        name: String,
        ty: TypeExpr,
        pos: Pos,
    },
    FnDecl {
        name: String,
        params: Vec<Param>,
        ret: Option<TypeExpr>,
        body: Box<Expr>,
        pos: Pos,
    },
    /// A return. The value is absent when the function answers unit, which is
    /// the one path a program has for leaving a unit branch: there is no unit
    /// literal, and returning the answer of a call that happens to be unit reads
    /// as though it meant that call's value.
    Return {
        value: Option<Expr>,
        pos: Pos,
    },
    /// `let Some(x) = init else { block }`.
    ///
    /// Reads the payload of an option into a name, and takes the block when
    /// there is no payload. The block has to leave, because the name is unbound
    /// on that path and the statements that follow read it.
    LetSome {
        name: String,
        init: Expr,
        /// The statements of the `else` block.
        otherwise: Vec<Stmt>,
        pos: Pos,
    },
    /// A counted loop. The counter is read-only inside the body and is not a
    /// binding the program can write, which is what keeps values immutable.
    For {
        name: String,
        from: Box<Expr>,
        to: Box<Expr>,
        body: Box<Expr>,
        pos: Pos,
    },
    /// A loop that runs while a condition holds. The condition is read once per
    /// pass, and the body is a block, so the loop is unbounded by construction in
    /// the one direction a counted loop cannot go: a device that reports readiness
    /// whenever it likes. Everything a counted loop guarantees still holds -- the
    /// counter was never the thing that made values immutable, the absence of
    /// assignment was -- and the loop adds no way to write a binding.
    While {
        cond: Box<Expr>,
        body: Box<Expr>,
        pos: Pos,
    },
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub stmts: Vec<Stmt>,
    /// The comments the source carries, in the order they were written.
    ///
    /// A comment is prose a program keeps, so the tree holds it and the printer
    /// puts it back where it was written rather than dropping it.
    pub comments: Vec<crate::Comment>,
}

/// One arm of a match: the pattern it answers, and the body it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    /// The name the payload binds inside the body, empty for the absent arm.
    pub binding: String,
    /// The body this arm runs when the pattern answers.
    pub body: Box<Expr>,
    /// Where the arm starts, for a diagnostic about this arm.
    pub pos: Pos,
}
