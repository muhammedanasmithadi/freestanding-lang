//! Tokenizer for Flint source text.
//!
//! Every token carries its byte offset, line, and column so later stages can
//! point at the exact token that failed.

use std::fmt;

/// A source position. Line and column are 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
    pub offset: usize,
    pub line: u32,
    pub col: u32,
}

impl Pos {
    pub const fn new(offset: usize, line: u32, col: u32) -> Self {
        Self { offset, line, col }
    }
}

impl fmt::Display for Pos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}, column {}", self.line, self.col)
    }
}

/// The kind of a token. Keywords are their own kinds so the parser never has
/// to compare strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tok {
    Ident,
    Int,
    Str,

    // Keywords
    Let,
    Use,
    Assert,
    Float,
    Type,
    Fn,
    If,
    Else,
    For,
    While,
    In,
    None,
    Some,
    Match,
    Return,
    True,
    False,

    // Punctuation
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,
    Arrow,
    Eq,
    EqEq,
    Bang,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,

    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: Tok,
    pub text: String,
    pub pos: Pos,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LexError {
    pub pos: Pos,
    pub message: String,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pos, self.message)
    }
}

impl std::error::Error for LexError {}

fn keyword(word: &str) -> Option<Tok> {
    Some(match word {
        "let" => Tok::Let,
        "assert" => Tok::Assert,
        "use" => Tok::Use,
        "type" => Tok::Type,
        "fn" => Tok::Fn,
        "if" => Tok::If,
        "else" => Tok::Else,
        "for" => Tok::For,
        "while" => Tok::While,
        "in" => Tok::In,
        "return" => Tok::Return,
        "true" => Tok::True,
        "false" => Tok::False,
        "None" => Tok::None,
        "Some" => Tok::Some,
        "match" => Tok::Match,
        _ => return None,
    })
}

struct Cursor<'a> {
    src: &'a str,
    chars: Vec<(usize, char)>,
    idx: usize,
    line: u32,
    col: u32,
}

impl<'a> Cursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            chars: src.char_indices().collect(),
            idx: 0,
            line: 1,
            col: 1,
        }
    }

    fn pos(&self) -> Pos {
        Pos::new(self.byte_idx(), self.line, self.col)
    }

    /// The byte offset of the character the cursor is on.
    ///
    /// `idx` counts characters and `char_indices` gives the byte offset of each
    /// one, so the two units are one lookup apart. Every slice of the source
    /// uses this, and using `idx` for a byte range works only until a program
    /// carries a character that is more than one byte long: after a three-byte
    /// ellipsis the character index sits two behind the byte offset, and a range
    /// built from the two starts after it ends, which is a panic rather than a
    /// diagnostic.
    fn byte_idx(&self) -> usize {
        self.chars
            .get(self.idx)
            .map(|(o, _)| *o)
            .unwrap_or(self.src.len())
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.idx).map(|(_, c)| *c)
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.idx + ahead).map(|(_, c)| *c)
    }

    fn bump(&mut self) -> Option<char> {
        let (_, c) = self.chars.get(self.idx).copied()?;
        self.idx += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }
}

/// Turn source text into tokens. The last token is always [`Tok::Eof`].
/// One line or block comment, with where it was written and what it says.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    /// Where the comment begins.
    pub pos: Pos,
    /// The text between the slashes, without them and without the newline.
    pub text: String,
}

/// The tokens a source spells, with the comments it carries beside them.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenStream {
    /// The tokens a parser reads, in order, with no comment among them.
    pub tokens: Vec<Token>,
    /// The comments, in the order they were written.
    pub comments: Vec<Comment>,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, LexError> {
    tokenize_stream(src).map(|stream| stream.tokens)
}

/// The tokens and the comments a source spells.
pub fn tokenize_stream(src: &str) -> Result<TokenStream, LexError> {
    let mut cur = Cursor::new(src);
    let mut out = Vec::new();
    let mut comments = Vec::new();

    loop {
        // Skip whitespace and comments.
        loop {
            match cur.peek() {
                Some(' ') | Some('\t') | Some('\r') => {
                    cur.bump();
                }
                Some('\n') => {
                    cur.bump();
                }
                Some('/') if cur.peek_at(1) == Some('/') => {
                    let start = cur.pos();
                    while let Some(c) = cur.peek() {
                        if c == '\n' {
                            break;
                        }
                        cur.bump();
                    }
                    // A comment is prose a program carries, so the lexer records
                    // it instead of dropping it, and the printer puts it back
                    // where the program wrote it.
                    let text: String = src[start.offset + 2..cur.byte_idx()].to_string();
                    comments.push(Comment { pos: start, text });
                }
                Some('/') if cur.peek_at(1) == Some('*') => {
                    let start = cur.pos();
                    cur.bump();
                    cur.bump();
                    let mut closed = false;
                    while let Some(c) = cur.bump() {
                        if c == '*' && cur.peek() == Some('/') {
                            cur.bump();
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        return Err(LexError {
                            pos: start,
                            message: "unterminated block comment".to_string(),
                        });
                    }
                    // The two bytes the closing `*/` occupies are removed from
                    // the end, and the end is the byte index rather than the
                    // character one for the reason `byte_idx` gives.
                    let end = cur.byte_idx().saturating_sub(2);
                    let text: String = src[start.offset + 2..end].to_string();
                    comments.push(Comment { pos: start, text });
                }
                _ => break,
            }
        }

        let pos = cur.pos();
        let Some(c) = cur.peek() else {
            out.push(Token {
                kind: Tok::Eof,
                text: String::new(),
                pos,
            });
            return Ok(TokenStream {
                tokens: out,
                comments,
            });
        };

        if c.is_ascii_digit() {
            let start = cur.idx;
            if c == '0' {
                match cur.peek_at(1) {
                    Some('x') => {
                        cur.bump();
                        cur.bump();
                        let digits_start = cur.idx;
                        while let Some(next) = cur.peek() {
                            if next.is_ascii_hexdigit() {
                                cur.bump();
                            } else {
                                break;
                            }
                        }
                        if digits_start == cur.idx {
                            // A hexadecimal literal names its digits after the
                            // prefix, so a prefix with none is not a number and
                            // the first non-hexadecimal character says why.
                            let message = match cur.peek() {
                                Some(next) if next.is_ascii_alphanumeric() || next == '_' => {
                                    format!("invalid hexadecimal digit '{next}' in integer literal")
                                }
                                _ => "hexadecimal integer literal '0x' needs at least one hexadecimal digit"
                                    .to_string(),
                            };
                            return Err(LexError { pos, message });
                        }
                        let text: String =
                            cur.chars[start..cur.idx].iter().map(|(_, c)| *c).collect();
                        out.push(Token {
                            kind: Tok::Int,
                            text,
                            pos,
                        });
                        continue;
                    }
                    Some('X') => {
                        return Err(LexError {
                            pos,
                            message: "hexadecimal integer literals begin with lowercase '0x'"
                                .to_string(),
                        });
                    }
                    _ => {}
                }
            }
            while let Some(c) = cur.peek() {
                if c.is_ascii_digit() {
                    cur.bump();
                } else {
                    break;
                }
            }
            // A digit run followed by a dot and another digit is one float, and
            // the dot is only a decimal point when a digit follows it, so a
            // loop's `0..5` and a float's `0.5` never collide.
            let has_point = cur.peek() == Some('.')
                && matches!(cur.peek_at(1), Some(next) if next.is_ascii_digit());
            if has_point {
                cur.bump();
                while let Some(c) = cur.peek() {
                    if c.is_ascii_digit() {
                        cur.bump();
                    } else {
                        break;
                    }
                }
            }
            // An exponent follows a fraction, and a decimal literal carries one
            // the same way every other language's does, so `1e300` is one token.
            let has_exponent = matches!(cur.peek(), Some('e') | Some('E'))
                && matches!(
                    cur.peek_at(1),
                    Some(next) if next.is_ascii_digit() || next == '+' || next == '-'
                );
            if has_exponent {
                cur.bump();
                if matches!(cur.peek(), Some('+') | Some('-')) {
                    cur.bump();
                }
                while let Some(c) = cur.peek() {
                    if c.is_ascii_digit() {
                        cur.bump();
                    } else {
                        break;
                    }
                }
            }
            let text: String = cur.chars[start..cur.idx].iter().map(|(_, c)| *c).collect();
            out.push(Token {
                kind: if has_point || has_exponent {
                    Tok::Float
                } else {
                    Tok::Int
                },
                text,
                pos,
            });
            continue;
        }

        if c == '_' || c.is_ascii_alphabetic() {
            let start = cur.idx;
            while let Some(c) = cur.peek() {
                if c == '_' || c.is_ascii_alphanumeric() {
                    cur.bump();
                } else {
                    break;
                }
            }
            let text: String = cur.chars[start..cur.idx].iter().map(|(_, c)| *c).collect();
            let kind = keyword(&text).unwrap_or(Tok::Ident);
            out.push(Token { kind, text, pos });
            continue;
        }

        if c == '"' {
            cur.bump();
            // A Flint string is a byte string, so its literals are assembled as
            // bytes. An ordinary character pushes its own UTF-8 bytes and an
            // octal escape pushes the single byte it names, which is what lets
            // a program write a byte outside the printable range.
            let mut value: Vec<u8> = Vec::new();
            let mut closed = false;
            while let Some(c) = cur.bump() {
                match c {
                    '"' => {
                        closed = true;
                        break;
                    }
                    '\\' => {
                        let Some(esc) = cur.bump() else {
                            break;
                        };
                        match esc {
                            'n' => value.push(b'\n'),
                            't' => value.push(b'\t'),
                            'r' => value.push(b'\r'),
                            '\\' => value.push(b'\\'),
                            '"' => value.push(b'"'),
                            // An octal escape names one byte in three digits or
                            // fewer, so the digits are read until a non-digit or
                            // the third one arrives.
                            '0'..='7' => {
                                let mut byte = esc as u8 - b'0';
                                let mut digits = 1;
                                while digits < 3 {
                                    let Some(next) = cur.peek() else { break };
                                    if !('0'..='7').contains(&next) {
                                        break;
                                    }
                                    cur.bump();
                                    byte = byte * 8 + (next as u8 - b'0');
                                    digits += 1;
                                }
                                value.push(byte);
                            }
                            other => {
                                return Err(LexError {
                                    pos,
                                    message: format!("unknown escape sequence \\{other}"),
                                })
                            }
                        }
                    }
                    other => {
                        let mut buf = [0u8; 4];
                        value.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                    }
                }
            }
            if !closed {
                return Err(LexError {
                    pos,
                    message: "unterminated string literal".to_string(),
                });
            }
            // The bytes become a string, and a byte outside the printable range
            // is carried as the escape that named it rather than as a character.
            let text = String::from_utf8(value).unwrap_or_default();
            out.push(Token {
                kind: Tok::Str,
                text,
                pos,
            });
            continue;
        }

        let two = cur.peek_at(1);
        let (kind, len) = match (c, two) {
            ('.', Some('.')) => (Tok::DotDot, 2),
            ('=', Some('=')) => (Tok::EqEq, 2),
            ('=', Some('>')) => (Tok::Arrow, 2),
            ('!', Some('=')) => (Tok::BangEq, 2),
            ('<', Some('=')) => (Tok::LtEq, 2),
            ('>', Some('=')) => (Tok::GtEq, 2),
            _ => {
                let kind = match c {
                    '(' => Tok::LParen,
                    ')' => Tok::RParen,
                    '{' => Tok::LBrace,
                    '}' => Tok::RBrace,
                    '[' => Tok::LBracket,
                    ']' => Tok::RBracket,
                    ',' => Tok::Comma,
                    ':' => Tok::Colon,
                    ';' => Tok::Semi,
                    '.' => Tok::Dot,
                    '=' => Tok::Eq,
                    '!' => Tok::Bang,
                    '<' => Tok::Lt,
                    '>' => Tok::Gt,
                    '+' => Tok::Plus,
                    '-' => Tok::Minus,
                    '*' => Tok::Star,
                    '/' => Tok::Slash,
                    '%' => Tok::Percent,
                    other => {
                        return Err(LexError {
                            pos,
                            message: format!("unexpected character '{other}'"),
                        })
                    }
                };
                (kind, 1)
            }
        };

        for _ in 0..len {
            cur.bump();
        }
        let text: String = cur.chars[cur.idx - len..cur.idx]
            .iter()
            .map(|(_, c)| *c)
            .collect();
        out.push(Token { kind, text, pos });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<Tok> {
        tokenize(src)
            .expect("lexes")
            .into_iter()
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn lexes_a_let_statement() {
        assert_eq!(
            kinds("let x = 42;"),
            vec![Tok::Let, Tok::Ident, Tok::Eq, Tok::Int, Tok::Semi, Tok::Eof]
        );
    }

    #[test]
    fn tracks_line_and_column() {
        let tokens = tokenize("let x = 1;\nlet y = 2;").expect("lexes");
        let second = tokens.iter().find(|t| t.text == "y").expect("finds y");
        assert_eq!((second.pos.line, second.pos.col), (2, 5));
    }

    #[test]
    fn lexes_two_character_operators() {
        assert_eq!(
            kinds("a == b != c <= d >= e => f"),
            vec![
                Tok::Ident,
                Tok::EqEq,
                Tok::Ident,
                Tok::BangEq,
                Tok::Ident,
                Tok::LtEq,
                Tok::Ident,
                Tok::GtEq,
                Tok::Ident,
                Tok::Arrow,
                Tok::Ident,
                Tok::Eof
            ]
        );
    }

    #[test]
    fn skips_line_and_block_comments() {
        assert_eq!(
            kinds("// gone\n1 /* also gone */ + 2"),
            vec![Tok::Int, Tok::Plus, Tok::Int, Tok::Eof]
        );
    }

    #[test]
    fn reads_string_escapes() {
        let tokens = tokenize(r#""a\nb""#).expect("lexes");
        assert_eq!(tokens[0].kind, Tok::Str);
        assert_eq!(tokens[0].text, "a\nb");
    }

    #[test]
    fn rejects_unknown_character() {
        let err = tokenize("let x = @;").expect_err("must fail");
        assert_eq!(err.pos.col, 9);
        assert!(
            err.message.contains("unexpected character"),
            "{}",
            err.message
        );
    }

    #[test]
    fn rejects_unterminated_string() {
        let err = tokenize("\"abc").expect_err("must fail");
        assert!(
            err.message.contains("unterminated string"),
            "{}",
            err.message
        );
    }

    #[test]
    fn rejects_unterminated_block_comment() {
        let err = tokenize("/* forever").expect_err("must fail");
        assert!(
            err.message.contains("unterminated block comment"),
            "{}",
            err.message
        );
    }

    #[test]
    fn lexes_a_hexadecimal_integer() {
        let tokens = tokenize("0x10 0xff 0xFF").expect("lexes");
        assert!(tokens.iter().take(3).all(|token| token.kind == Tok::Int));
        assert_eq!(tokens[0].text, "0x10");
        assert_eq!(tokens[1].text, "0xff");
        assert_eq!(tokens[2].text, "0xFF");
    }

    #[test]
    fn rejects_a_hexadecimal_prefix_without_digits() {
        let err = tokenize("let x = 0x;").expect_err("must fail");
        assert_eq!(err.pos.col, 9);
        assert!(
            err.message.contains("hexadecimal"),
            "{}",
            err.message
        );
        assert!(err.message.contains("digit"), "{}", err.message);
    }

    #[test]
    fn rejects_a_non_hexadecimal_digit() {
        let err = tokenize("let x = 0xg;").expect_err("must fail");
        assert_eq!(err.pos.col, 9);
        assert_eq!(err.message, "invalid hexadecimal digit 'g' in integer literal");
    }

    #[test]
    fn rejects_an_uppercase_hexadecimal_prefix() {
        let err = tokenize("let x = 0X10;").expect_err("must fail");
        assert_eq!(err.pos.col, 9);
        assert!(
            err.message.contains("lowercase '0x'"),
            "{}",
            err.message
        );
    }
}
