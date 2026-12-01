//! Prints a program back as canonical Flint source.
//!
//! The printer is precedence aware, so printing and re-parsing yields the same
//! tree. That property is what lets the compiler round-trip source without
//! changing meaning.

/// The byte a newline is, written as a number so no tool mangles it.
const NEWLINE: char = unsafe { char::from_u32_unchecked(10) };
use std::fmt::Write;

use crate::ast::*;

fn binary_precedence(op: BinOp) -> u8 {
    match op {
        BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => 0,
        BinOp::Add | BinOp::Sub => 1,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 2,
    }
}

/// The precedence of an expression. Higher binds tighter.
fn precedence(expr: &Expr) -> u8 {
    match expr {
        Expr::Binary { op, .. } => binary_precedence(*op),
        Expr::Unary { .. } => 3,
        _ => 4,
    }
}

struct Printer {
    /// The statements that follow the one being printed. Empty means
    /// nothing follows, which is when a trailing semicolon is optional.
    trailing_statements: Vec<Stmt>,
    out: String,
    indent: usize,
}

impl Printer {
    fn push_indent(&mut self) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn expr(&mut self, expr: &Expr, min_precedence: u8) {
        let needs_parens = precedence(expr) < min_precedence;
        if needs_parens {
            self.out.push('(');
        }
        self.expr_inner(expr);
        if needs_parens {
            self.out.push(')');
        }
    }

    fn expr_inner(&mut self, expr: &Expr) {
        match expr {
            Expr::Int { value, .. } => {
                let _ = write!(self.out, "{value}");
            }
            Expr::None { .. } => {
                self.out.push_str("None");
            }
            Expr::Some { value, .. } => {
                self.out.push_str("Some(");
                self.expr(value, 0);
                self.out.push(')');
            }
            Expr::Match { subject, arms, .. } => {
                self.out.push_str("match ");
                self.expr(subject, 0);
                self.out.push_str(" {\n");
                self.indent += 1;
                for (index, arm) in arms.iter().enumerate() {
                    self.push_indent();
                    if arm.binding.is_empty() {
                        self.out.push_str("None => ");
                    } else {
                        self.out.push_str("Some(");
                        self.out.push_str(&arm.binding);
                        self.out.push_str(") => ");
                    }
                    self.expr(&arm.body, 0);
                    if index + 1 < arms.len() {
                        self.out.push(',');
                    }
                    self.out.push('\n');
                }
                self.indent -= 1;
                self.push_indent();
                self.out.push('}');
            }
            Expr::Bool { value, .. } => {
                let _ = write!(self.out, "{value}");
            }
            Expr::Str { value, .. } => {
                let _ = write!(self.out, "{:?}", value);
            }
            Expr::Var { name, .. } => self.out.push_str(name),
            Expr::Unary { op, operand, .. } => {
                self.out.push_str(op.symbol());
                self.expr(operand, 3);
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let prec = binary_precedence(*op);
                self.expr(lhs, prec);
                self.out.push(' ');
                self.out.push_str(op.symbol());
                self.out.push(' ');
                self.expr(rhs, prec + 1);
            }
            Expr::Float { text, .. } => {
                self.out.push_str(text);
            }
            Expr::Index { object, index, .. } => {
                self.expr(object, 5);
                self.out.push('[');
                self.expr(index, 0);
                self.out.push(']');
            }
            Expr::Array { elements, .. } => {
                self.out.push('[');
                for (index, element) in elements.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.expr(element, 0);
                }
                self.out.push(']');
            }
            Expr::Call { callee, args, .. } => {
                self.expr(callee, 4);
                self.out.push('(');
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.expr(arg, 0);
                }
                self.out.push(')');
            }
            Expr::FieldAccess { object, name, .. } => {
                self.expr(object, 4);
                self.out.push('.');
                self.out.push_str(name);
            }
            Expr::Record { fields, spread, .. } => {
                self.out.push_str("{ ");
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.out.push_str(&field.name);
                    self.out.push_str(": ");
                    self.expr(&field.value, 0);
                }
                // The spread prints first, because a field the literal names
                // wins over whatever the base holds for it and the base's own
                // fields fill the rest.
                if let Some(base) = spread {
                    if !fields.is_empty() {
                        self.out.push_str(", ");
                    }
                    self.out.push_str("..");
                    self.expr(base, 0);
                }
                self.out.push_str(" }");
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.out.push_str("if ");
                self.expr(cond, 0);
                self.out.push(' ');
                self.expr_inner(then_branch);
                if let Some(else_branch) = else_branch {
                    self.out.push_str(" else ");
                    self.expr_inner(else_branch);
                }
            }
            Expr::Block { stmts, .. } => {
                self.out.push_str("{\n");
                self.indent += 1;
                for (index, stmt) in stmts.iter().enumerate() {
                    self.trailing_statements = stmts[index + 1..].to_vec();
                    self.stmt(stmt);
                }
                self.indent -= 1;
                self.push_indent();
                self.out.push('}');
            }
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        self.push_indent();
        match stmt {
            Stmt::Assert { cond, message, .. } => {
                self.out.push_str("assert ");
                self.expr(cond, 0);
                self.out.push_str(", ");
                self.expr(message, 0);
                self.out.push(';');
                self.out.push(NEWLINE);
            }
            Stmt::Use { path, .. } => {
                self.out.push_str("use ");
                self.out.push('"');
                self.out.push_str(path);
                self.out.push('"');
                self.out.push(';');
                self.out.push(NEWLINE);
            }
            Stmt::Let { name, ty, init, .. } => {
                self.out.push_str("let ");
                self.out.push_str(name);
                if let Some(ty) = ty {
                    self.out.push_str(": ");
                    self.type_expr(ty);
                }
                self.out.push_str(" = ");
                self.expr(init, 0);
                self.out.push_str(";\n");
            }
            Stmt::TypeAlias { name, ty, .. } => {
                self.out.push_str("type ");
                self.out.push_str(name);
                self.out.push_str(" = ");
                self.type_expr(ty);
                self.out.push_str(";\n");
            }
            Stmt::FnDecl {
                name,
                params,
                ret,
                body,
                ..
            } => {
                self.out.push_str("fn ");
                self.out.push_str(name);
                self.out.push('(');
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    if let Some(name) = &param.name {
                        self.out.push_str(name);
                        self.out.push_str(": ");
                    }
                    self.type_expr(&param.ty);
                }
                self.out.push(')');
                if let Some(ret) = ret {
                    self.out.push_str(": ");
                    self.type_expr(ret);
                }
                self.out.push(' ');
                self.expr_inner(body);
                self.out.push('\n');
            }
            Stmt::For {
                name,
                from,
                to,
                body,
                ..
            } => {
                self.push_indent();
                self.out.push_str("for ");
                self.out.push_str(name);
                self.out.push_str(" in ");
                self.expr(from, 0);
                self.out.push_str("..");
                self.expr(to, 0);
                self.out.push(' ');
                self.expr_inner(body);
                self.out.push('\n');
            }
            Stmt::Return { value, .. } => {
                self.out.push_str("return ");
                self.expr(value, 0);
                self.out.push_str(";\n");
            }
            Stmt::Expr(expr) => {
                // Whether anything follows is read before the expression is
                // printed, because a nested block overwrites the list while it
                // prints its own statements.
                let followed = !self.trailing_statements.is_empty();
                self.expr(expr, 0);
                // A block or an if expression ends in its own closing brace, so
                // its semicolon is dropped only when nothing follows it. Every
                // other expression keeps its semicolon, and a block or an if
                // that something follows needs one too, which is the same rule
                // the parser reads.
                let drops = matches!(expr, Expr::Block { .. } | Expr::If { .. }) && !followed;
                if !drops {
                    self.out.push(';');
                }
                self.out.push('\n');
            }
        }
    }

    fn type_expr(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Name { name, .. } => self.out.push_str(name),
            TypeExpr::Option { inner, .. } => {
                self.out.push_str("Option(");
                self.type_expr(inner);
                self.out.push(')');
            }
            TypeExpr::Array { inner, .. } => {
                self.out.push('[');
                self.type_expr(inner);
                self.out.push(']');
            }
            TypeExpr::Record { fields, .. } => {
                self.out.push_str("{ ");
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    self.out.push_str(&field.name);
                    self.out.push_str(": ");
                    self.type_expr(&field.ty);
                }
                self.out.push_str(" }");
            }
            TypeExpr::Fn { params, ret, .. } => {
                self.out.push('(');
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        self.out.push_str(", ");
                    }
                    if let Some(name) = &param.name {
                        self.out.push_str(name);
                        self.out.push_str(": ");
                    }
                    self.type_expr(&param.ty);
                }
                self.out.push_str(") => ");
                match ret {
                    Some(ret) => self.type_expr(ret),
                    None => self.out.push_str("void"),
                }
            }
        }
    }
}

/// Print a program as canonical source text.
pub fn print_program(program: &Program) -> String {
    let mut printer = Printer {
        out: String::new(),
        indent: 0,
        trailing_statements: Vec::new(),
    };
    for (index, stmt) in program.stmts.iter().enumerate() {
        printer.trailing_statements = program.stmts[index + 1..].to_vec();
        printer.stmt(stmt);
    }
    printer.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use flint_lexer::tokenize;

    fn round_trip(src: &str) -> String {
        let program = parse(tokenize(src).expect("lexes")).expect("parses");
        print_program(&program)
    }

    #[test]
    fn prints_a_let_statement() {
        assert_eq!(round_trip("let x = 1;"), "let x = 1;\n");
    }

    #[test]
    fn drops_the_semicolon_after_a_block_expression() {
        let printed = round_trip("fn f(): int { if true { return 1; } else { return 2; } }");
        assert_eq!(
            printed,
            "fn f(): int {\n    if true {\n        return 1;\n    } else {\n        return 2;\n    }\n}\n"
        );
    }

    #[test]
    fn keeps_precedence_when_printing() {
        let printed = round_trip("let x = (1 + 2) * 3;");
        assert_eq!(printed, "let x = (1 + 2) * 3;\n");
    }

    #[test]
    fn drops_redundant_parentheses() {
        let printed = round_trip("let x = ((1 + 2)) * 3;");
        assert_eq!(printed, "let x = (1 + 2) * 3;\n");
    }

    #[test]
    fn parenthesizes_a_right_hand_sum() {
        let printed = round_trip("let x = 1 + (2 + 3);");
        assert_eq!(printed, "let x = 1 + (2 + 3);\n");
    }

    #[test]
    fn prints_a_function_declaration() {
        let printed = round_trip("fn add(a: int, b: int): int { return a + b; }");
        assert_eq!(
            printed,
            "fn add(a: int, b: int): int {\n    return a + b;\n}\n"
        );
    }

    #[test]
    fn printing_is_stable_across_repeated_parsing() {
        // Positions shift between parses, so equality is checked on printed
        // text. A stable fixed point means the printer and the parser agree
        // on precedence and shape.
        let src = "type Point = { x: int, y: int };\nfn area(p: Point): int { return p.x * p.y; }\nlet p = { x: 2, y: 3 };\nlet x = (1 + 2) * 3;\nlet y = if p.x > 0 { 1 } else { 2 };\n";
        let once = print_program(&parse(tokenize(src).expect("lexes")).expect("parses"));
        let twice = print_program(&parse(tokenize(&once).expect("lexes")).expect("parses"));
        assert_eq!(once, twice);
    }
}
