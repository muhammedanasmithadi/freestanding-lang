//! Flint syntax: the abstract syntax tree, the parser, and the printer.

pub mod ast;
pub mod parser;
pub mod print;

use std::fmt;

pub use ast::*;
pub use parser::{parse, ParseError, Parser};
pub use print::print_program;

pub use flint_lexer::{LexError, Pos, Tok, Token};

/// Any failure while turning source text into a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlintError {
    Lex(LexError),
    Parse(ParseError),
}

impl fmt::Display for FlintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FlintError::Lex(err) => write!(f, "{err}"),
            FlintError::Parse(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for FlintError {}

impl From<LexError> for FlintError {
    fn from(err: LexError) -> Self {
        FlintError::Lex(err)
    }
}

impl From<ParseError> for FlintError {
    fn from(err: ParseError) -> Self {
        FlintError::Parse(err)
    }
}

/// Tokenize and parse source text in one step.
pub fn parse_source(src: &str) -> Result<Program, FlintError> {
    let tokens = flint_lexer::tokenize(src)?;
    Ok(parse(tokens)?)
}
