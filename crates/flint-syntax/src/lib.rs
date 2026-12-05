//! Flint syntax: the abstract syntax tree, the parser, and the printer.

pub mod ast;
pub mod parser;
pub mod print;

use std::fmt;

pub use ast::*;
pub use parser::{parse, ParseError, Parser};
pub use print::print_program;

pub use flint_lexer::{Comment, LexError, Pos, Tok, Token};

/// Any failure while turning source text into a tree.

#[derive(Debug, Clone, PartialEq)]
pub enum FlintError {
    Lex(LexError),
    Parse(ParseError),
    /// A `use` names a file that cannot be read, or a cycle of files that
    /// includes this one.
    Use(UseError),
}

impl fmt::Display for FlintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FlintError::Lex(err) => write!(f, "{err}"),
            FlintError::Parse(err) => write!(f, "{err}"),
            FlintError::Use(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for FlintError {}

/// A file a `use` cannot name, or a chain of them that includes this one.
#[derive(Debug, Clone, PartialEq)]
pub struct UseError {
    /// The file that wrote the `use` that failed, which is not always the file
    /// the driver was given: a cycle through a third file closes in the third
    /// one, and a diagnostic naming the root sends a reader to a line that holds
    /// neither the `use` nor the reason.
    pub path: String,
    /// Where the `use` that failed is written.
    pub pos: Pos,
    /// What is wrong with the file or the chain.
    pub message: String,
}

impl fmt::Display for UseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{},{}: {}",
            self.path, self.pos.line, self.pos.col, self.message
        )
    }
}

impl std::error::Error for UseError {}

impl From<UseError> for FlintError {
    fn from(err: UseError) -> Self {
        FlintError::Use(err)
    }
}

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
/// The program a file names, with every `use` expanded into the file it names.
///
/// The used file's statements are laid out before this file's own, in the order
/// the uses appear, so a program that uses two libraries sees the first one's
/// declarations and then the second's, and its own statements last. A file that
/// uses itself, directly or through a chain, is refused, because the expansion
/// would never finish.
///
/// The path a `use` names is resolved relative to the file that writes it, so a
/// program in a subdirectory names its neighbour without a prefix.
pub fn resolve_uses(program: &Program, from: &std::path::Path) -> Result<Program, FlintError> {
    let mut merged: Vec<Stmt> = Vec::new();
    let mut open: Vec<std::path::PathBuf> =
        vec![std::fs::canonicalize(from).unwrap_or_else(|_| from.to_path_buf())];
    // A file reached by two paths is laid out once. `open` is the chain being
    // walked right now and is what catches a cycle; `laid` is every file this
    // expansion has already read, and a second path to one of them contributes
    // nothing. The two are separate because a diamond is not a cycle: a file two
    // libraries share is the ordinary case, and refusing it was what stopped a
    // shared file from importing another shared file.
    let mut laid: Vec<std::path::PathBuf> = Vec::new();
    expand(program, from, &mut merged, &mut open, &mut laid)?;
    Ok(Program {
        stmts: merged,
        comments: program.comments.clone(),
    })
}

/// Lay a program's statements into `merged`, replacing each `use` with the
/// statements of the file it names.
fn expand(
    program: &Program,
    from: &std::path::Path,
    merged: &mut Vec<Stmt>,
    open: &mut Vec<std::path::PathBuf>,
    laid: &mut Vec<std::path::PathBuf>,
) -> Result<(), FlintError> {
    for stmt in &program.stmts {
        let Stmt::Use { path, pos } = stmt else {
            merged.push(stmt.clone());
            continue;
        };
        // A `use` names a file beside the one that writes it.
        let used = match from.parent() {
            Some(dir) => dir.join(path),
            None => std::path::PathBuf::from(path),
        };
        let canonical = std::fs::canonicalize(&used).unwrap_or_else(|_| used.clone());
        // Both failures name the file that wrote the `use`, which is `from`: the
        // cycle closes here and the unreadable file is named here, and a reader
        // must be sent to this file's line rather than the root's.
        let written_in = from.display().to_string();
        if open.contains(&canonical) {
            return Err(UseError {
                path: written_in,
                pos: *pos,
                message: format!(
                    "`use \"{path}\"` is a cycle, and the chain through it never ends"
                ),
            }
            .into());
        }
        // Already laid out by an earlier path, so this path adds nothing. The
        // file is not read again and its statements are not duplicated.
        if laid.contains(&canonical) {
            continue;
        }
        let source = std::fs::read_to_string(&used).map_err(|err| UseError {
            path: written_in,
            pos: *pos,
            message: format!("cannot read {path}: {err}"),
        })?;
        let used_program = parse_source(&source)?;
        laid.push(canonical.clone());
        open.push(canonical);
        expand(&used_program, &used, merged, open, laid)?;
        open.pop();
    }
    Ok(())
}

pub fn parse_source(src: &str) -> Result<Program, FlintError> {
    let stream = flint_lexer::tokenize_stream(src)?;
    parse_with_comments(stream)
}

/// The tree a token stream spells, with the comments it carries.
pub fn parse_with_comments(stream: flint_lexer::TokenStream) -> Result<Program, FlintError> {
    let flint_lexer::TokenStream { tokens, comments } = stream;
    let mut program = parse(tokens)?;
    program.comments = comments
        .into_iter()
        .map(|comment| Comment {
            pos: comment.pos,
            text: comment.text,
        })
        .collect();
    Ok(program)
}
