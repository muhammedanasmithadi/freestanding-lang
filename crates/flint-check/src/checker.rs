//! The type checker.
//!
//! Two passes run over the tree. The first collects every function signature
//! and type alias, so a function may call one declared later. The second walks
//! the statements and reports what does not check.
//!
//! The checker keeps no error type and no `any`. A subexpression that fails to
//! check gets [`Type::Never`] instead, and `Never` is assignable to everything,
//! so one mistake reports one diagnostic rather than a cascade.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::errors::{Code, Diagnostic};
use crate::runtime;
use crate::types::{record, is_float_array, RecordField, Type};
use flint_lexer::Pos;
use flint_syntax::ast::{BinOp, Expr, Field, Param, Program, Stmt, TypeExpr, UnOp};

/// Check a program the way `check_program` does, and answer with the type one
/// named binding holds in the outermost scope afterwards.
///
/// A program that reads a line and answers a value needs to know what the value
/// is before it can print it, and the walk that checks is the walk that knows.
/// The outermost scope survives the check, because a top-level binding lives in
/// the one scope every statement shares.
pub fn check_program_for_type(program: &Program, name: &str) -> Result<Type, Vec<Diagnostic>> {
    let mut checker = Checker {
        bridge: bridge_table(),
        aliases: HashMap::new(),
        resolving: Vec::new(),
        scopes: vec![HashMap::new()],
        diags: Vec::new(),
    };
    checker.collect_signatures(&program.stmts);
    for stmt in &program.stmts {
        checker.check_stmt(stmt, Ctx::new());
    }
    checker
        .diags
        .sort_by_key(|diag| (diag.pos.line, diag.pos.col));
    if !checker.diags.is_empty() {
        return Err(checker.diags);
    }
    match checker.scopes.first().and_then(|scope| scope.get(name)) {
        Some(found) => Ok(found.ty.clone()),
        None => Err(Vec::new()),
    }
}

/// Check a whole program and return every diagnostic it finds. The list is
/// ordered by the position of the failure.
pub fn check_program(program: &Program) -> Vec<Diagnostic> {
    let mut checker = Checker {
        bridge: bridge_table(),
        aliases: HashMap::new(),
        resolving: Vec::new(),
        scopes: vec![HashMap::new()],
        diags: Vec::new(),
    };
    checker.collect_signatures(&program.stmts);
    for stmt in &program.stmts {
        checker.check_stmt(stmt, Ctx::new());
    }
    // Pass one reports a duplicate declaration before pass two reaches the
    // statements, so the list is sorted into file order before anyone sees it.
    checker
        .diags
        .sort_by_key(|diag| (diag.pos.line, diag.pos.col));
    checker.diags
}

/// The bridge a program may call without writing the declaration out.
fn bridge_table() -> HashMap<String, Type> {
    crate::runtime::RUNTIME
        .iter()
        .map(|entry| {
            let (params, ret) = crate::runtime::signature(entry);
            (entry.symbol.to_string(), Type::function(params, ret))
        })
        .collect()
}

/// What a name is bound to in one scope, and whether the accumulator it holds
/// is still this owner's.
///
/// The language has no linear types, so the one-owner rule for an accumulator
/// is held here instead. A push and a freeze both take their accumulator and
/// hand nothing back that shares it, so the binding that named it is spent the
/// moment the call is checked, and a read of a spent binding is a second owner
/// for a cell that is not there.
#[derive(Clone)]
struct Bind {
    /// The type the name holds.
    ty: Type,
    /// Whether the accumulator this binding names is still live. A binding that
    /// is not an accumulator always is.
    live: bool,
}

/// What a subexpression is checked against.
///
/// `expected` is the type the position demands, when a position demands one.
/// `ret` is the return type of the function we are inside, so a `return` in a
/// nested block is still checked against it.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    expected: Option<&'a Type>,
    ret: Option<&'a Type>,
    /// True in the position a call reads the accumulator it is given. A read of
    /// an accumulator there is the one read the language allows: the call that
    /// pushes it or freezes it, or the function that takes it over.
    consumes: bool,
    /// Some when an operand of `==` or `!=` is being checked, carrying the
    /// operator's position. A register named there is refused with the
    /// comparison's own code and at the operator, because the mistake is the
    /// comparison rather than the name it happens to sit beside.
    compared: Option<Pos>,
}

impl<'a> Ctx<'a> {
    /// A statement outside any function.
    fn new() -> Self {
        Self {
            expected: None,
            ret: None,
            consumes: false,
            compared: None,
        }
    }

    /// Inside the body of a function with this return type.
    fn returning(ret: &'a Type) -> Self {
        Self {
            expected: None,
            ret: Some(ret),
            consumes: false,
            compared: None,
        }
    }

    /// The same context with no expected type.
    fn untyped(self) -> Self {
        Self {
            expected: None,
            ..self
        }
    }

    /// The same context with a new expected type.
    fn expecting(self, ty: &'a Type) -> Self {
        Self {
            expected: Some(ty),
            ..self
        }
    }

    /// The same context in the position a call reads an accumulator from, when
    /// the argument is the name it hands over.
    fn consuming(self, hands_over: bool) -> Self {
        Self {
            consumes: hands_over,
            ..self
        }
    }

    /// The same context, marking the expression as an operand of a comparison,
    /// at the operator the program wrote.
    fn compared(self, op: BinOp, pos: Pos) -> Self {
        let _ = op;
        Self {
            compared: Some(pos),
            ..self
        }
    }
}

/// Whether a runtime table entry accepts a type a program declared for it.
///
/// The table spells two wildcard shapes: a single word, which `never` names, and
/// a block of anything, which `[never]` names. A program declares either as the
/// type it actually holds, and the runtime moves the words without looking, so
/// the declaration is accepted. This is the only place a `never` in the table is
/// a wildcard rather than the bottom type, and keeping the rule local is what
/// lets a declared `never` refuse a value everywhere else.
/// Whether a type expression spells one of the two wildcard shapes a runtime
/// table uses.
///
/// `never` names a word the runtime moves without reading, and `[never]` names a
/// block whose elements nothing reads. Both accept any type at a call, which is
/// what makes them useful to the table and dangerous in a declaration the
/// program itself defines.
///
/// The spelling is checked rather than the resolved type, because a name that
/// resolves to nothing also answers `never`, and a program that misspelled a
/// type deserves the diagnostic about the name.
fn spells_wildcard(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Name { name, .. } => name == "never",
        TypeExpr::Array { inner, .. } => {
            matches!(&**inner, TypeExpr::Name { name, .. } if name == "never")
        }
        // An accumulator whose elements nothing reads is the same leak: a
        // caller hands an accumulator of any element type to a body that
        // pushes values of its own into it.
        TypeExpr::Transient { inner, .. } => {
            matches!(&**inner, TypeExpr::Name { name, .. } if name == "never")
        }
        _ => false,
    }
}

fn bridge_accepts(found: &Type, want: &Type) -> bool {
    if matches!(want, Type::Never) {
        return true;
    }
    Type::assignable(found, want)
}

struct Checker {
    aliases: HashMap<String, Type>,
    /// The declarations currently being resolved. A name found here is a
    /// declaration that refers to itself, and it is cut to an alias name
    /// instead of being unfolded, because unfolding a recursive declaration
    /// never finishes.
    resolving: Vec<String>,
    scopes: Vec<HashMap<String, Bind>>,
    /// The bridge, bound once, so a program may call a runtime symbol without
    /// writing the declaration out.
    bridge: HashMap<String, Type>,
    diags: Vec<Diagnostic>,
}

impl Checker {
    /// Pass one. Function signatures and type aliases are collected here, in
    /// source order, without reporting anything. The statements that name a
    /// type report its problems in pass two, where each statement is visited
    /// once.
    fn collect_signatures(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            match stmt {
                Stmt::TypeAlias { name, ty, .. } => {
                    // The name is on the stack while its own body is being
                    // resolved, so a self-reference inside it is cut rather
                    // than unfolded.
                    self.resolving.push(name.clone());
                    let resolved = self.resolve_type(ty, false);
                    self.resolving.pop();
                    self.aliases
                        .insert(name.clone(), crate::types::alias(name, resolved));
                }
                Stmt::FnDecl {
                    name,
                    params,
                    ret,
                    pos,
                    ..
                } => {
                    let (param_types, ret_ty) = self.signature(params, ret.as_ref(), false);
                    self.declare(name, Type::function(param_types, ret_ty), *pos, "declared");
                }
                _ => {}
            }
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt, ctx: Ctx<'_>) {
        match stmt {
            // A \ is replaced before anything checks against it, so this
            // arm holds the shape that survives a program that reaches it
            // anyway: nothing.
            Stmt::Assert { cond, message, pos } => {
                // The condition must be a bool and the message a string, which
                // is the same pair of rules every other condition and every
                // other written-down string carries.
                let found = self.check_expr(cond, Ctx::new());
                self.require(
                    Code::ConditionNotBool,
                    &found,
                    &Type::Bool,
                    *pos,
                    format_args!("the condition of an assert must be a bool"),
                );
                let message_ty = self.check_expr(message, Ctx::new());
                if !Type::assignable(&message_ty, &Type::Str) {
                    self.diag(
                        Code::AnnotationMismatch,
                        format!("the message of an assert must be a string, found {message_ty}"),
                        *pos,
                    );
                }
            }
            // A `use` that reaches the checker is one the expander did not
            // lay out, which is a `use` written somewhere other than the top
            // level: the expansion walks the top level only, so such a program
            // used to run with no error and without the names it asked for.
            Stmt::Use { path, pos } => {
                self.diag(
                    Code::UseNotAtTopLevel,
                    format!(
                        "a `use` belongs at the top level, and `use \"{path}\"` here adds nothing"
                    ),
                    *pos,
                );
            }
            Stmt::Let {
                name,
                ty,
                init,
                pos,
                ..
            } => self.check_let(name, ty.as_ref(), init, *pos, ctx),
            Stmt::TypeAlias { name, ty, .. } => {
                // Pass one already recorded this alias quietly. Recording it
                // again here reports the diagnostics of its type expression.
                // The guard cuts the self-reference the same way, so the two
                // passes agree on the shape they store.
                self.resolving.push(name.clone());
                let resolved = self.resolve_type(ty, true);
                self.resolving.pop();
                self.aliases
                    .insert(name.clone(), crate::types::alias(name, resolved));
            }
            Stmt::FnDecl {
                name,
                params,
                ret,
                body,
                ..
            } => self.check_fn(name, params, ret.as_ref(), body),
            Stmt::For {
                name,
                from,
                to,
                body,
                ..
            } => {
                // Both bounds are ints, and the counter is read-only inside
                // the body, so nothing the body does can move the bound.
                let from_ty = self.check_expr(from, ctx.untyped());
                let to_ty = self.check_expr(to, ctx.untyped());
                self.require_int(&from_ty, from, "the lower bound of a loop");
                self.require_int(&to_ty, to, "the upper bound of a loop");
                // The counter binds in a scope of its own, so a body that
                // binds the same name shadows it and leaves the counter alone.
                let taken = self.snapshot_live();
                self.scopes.push(HashMap::new());
                self.declare(name, Type::Int, expr_pos(from), "bound");
                let _ = self.check_expr(body, Ctx::new());
                self.scopes.pop();
                // A range may run zero passes, and a descending one does, so
                // what the body spends is not spent by the program.
                self.restore_live(&taken);
            }
            // A while condition is a bool, and the body is a block in a scope of
            // its own. The loop guarantees nothing a for did not, and it adds no
            // way to write a binding: the only thing that makes values immutable
            // is the absence of assignment, and neither loop carries one.
            Stmt::While { cond, body, pos } => {
                let cond_ty = self.check_expr(cond, ctx.untyped());
                if cond_ty != Type::Bool {
                    self.diag(
                        Code::ConditionNotBool,
                        format!("the condition of a while must be a bool, found {cond_ty}"),
                        *pos,
                    );
                }
                let taken = self.snapshot_live();
                self.scopes.push(HashMap::new());
                let _ = self.check_expr(body, Ctx::new());
                self.scopes.pop();
                // The condition is read before the first pass, so a body that
                // never runs spent nothing.
                self.restore_live(&taken);
            }
            Stmt::Return { value, pos } => self.check_return(value.as_ref(), *pos, ctx),
            Stmt::LetSome {
                name,
                init,
                otherwise,
                pos,
            } => {
                self.check_let_some(name, init, otherwise, *pos, ctx);
            }
            Stmt::Expr(expr) => {
                self.check_expr(expr, ctx.untyped());
            }
        }
    }

    /// Check a block. A block is a new scope, and so is every branch of an
    /// `if`, because a branch is a block.
    fn check_block(&mut self, stmts: &[Stmt], ctx: Ctx<'_>) -> Type {
        self.scopes.push(HashMap::new());
        self.hoist_functions(stmts);
        let mut ty = Type::Unit;
        for (index, stmt) in stmts.iter().enumerate() {
            let is_last = index + 1 == stmts.len();
            match stmt {
                Stmt::Expr(expr) => {
                    let inner = if is_last { ctx } else { ctx.untyped() };
                    ty = self.check_expr(expr, inner);
                }
                Stmt::Return { value, pos } => {
                    self.check_return(value.as_ref(), *pos, ctx);
                    if is_last {
                        ty = Type::Never;
                    }
                }
                _ => {
                    self.check_stmt(stmt, ctx.untyped());
                    if is_last {
                        ty = Type::Unit;
                    }
                }
            }
        }
        self.scopes.pop();
        ty
    }

    /// A function declared inside a block is visible to the statements that
    /// follow it in that block, so its signature is bound before any statement
    /// is checked.
    fn hoist_functions(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            if let Stmt::FnDecl {
                name,
                params,
                ret,
                pos,
                ..
            } = stmt
            {
                let (param_types, ret_ty) = self.signature(params, ret.as_ref(), false);
                self.declare(name, Type::function(param_types, ret_ty), *pos, "declared");
            }
        }
    }

    fn check_let(
        &mut self,
        name: &str,
        ty: Option<&TypeExpr>,
        init: &Expr,
        pos: Pos,
        ctx: Ctx<'_>,
    ) {
        let declared = ty.and_then(|ty| self.resolve_type_checked(ty, true));
        let got = match &declared {
            Some(want) => self.check_expr(init, ctx.expecting(want)),
            None => self.check_expr(init, ctx.untyped()),
        };
        if let Some(want) = &declared {
            self.require(
                Code::AnnotationMismatch,
                &got,
                want,
                pos,
                format_args!("`let {name}` declares {want} but the initializer is {got}"),
            );
        }
        self.declare(name, got, pos, "bound");
    }

    fn check_fn(&mut self, name: &str, params: &[Param], ret: Option<&TypeExpr>, body: &Expr) {
        // A declaration with an empty body names a runtime symbol, so its
        // signature is compared against the table the runtime answers. Without
        // that check the declaration is the only place a signature can drift.
        let empty = matches!(body, Expr::Block { stmts, .. } if stmts.is_empty());
        if empty {
            // The six symbols the checker types itself cannot be declared. The
            // table spells their shapes with an element type of `never`, because
            // the element type is the program's, so no shape a program writes
            // can agree with the one the checker computes: the comparison would
            // either pass a type the checker never answers or refuse a
            // declaration the spec promises is refused.
            if matches!(
                name,
                "flint_rt_transient_new"
                    | "flint_rt_transient_push"
                    | "flint_rt_transient_freeze"
                    | "flint_rt_volatile_u64"
                    | "flint_rt_volatile_read"
                    | "flint_rt_volatile_write"
            ) {
                self.diag(
                    Code::RuntimeSignatureMismatch,
                    format!(
                        "`{name}` is one of the six the compiler types itself, and a declaration of one cannot agree with a shape the checker computes"
                    ),
                    expr_pos(body),
                );
                return;
            }
            if let Some(entry) = runtime::find(name) {
                let (wanted_params, wanted_ret) = runtime::signature(entry);
                let (found_params, found_ret) = self.signature(params, ret, false);
                // The table's wildcard entries are written any way the program
                // likes, so the comparison accepts anything the table names as
                // a wildcard. A declared `never` is a different thing: it is the
                // type of a path that cannot finish, and a return statement is
                // checked against it with the usual rule.
                let params_match = found_params.len() == wanted_params.len()
                    && found_params
                        .iter()
                        .zip(wanted_params.iter())
                        .all(|(found, want)| bridge_accepts(found, want));
                if !params_match || !Type::assignable(&found_ret, &wanted_ret) {
                    self.diag(
                        Code::RuntimeSignatureMismatch,
                        format!(
                            "`{name}` declares {} but the runtime answers {}",
                            Spell {
                                params: &found_params,
                                ret: &found_ret
                            },
                            Spell {
                                params: &wanted_params,
                                ret: &wanted_ret
                            }
                        ),
                        expr_pos(body),
                    );
                    return;
                }
                // The declaration is the authority on the signature a call
                // carries, because a call is checked against this program's own
                // words. The table validated the declaration above, and the two
                // agree, so a program that declared a wildcard entry as the type
                // it holds has calls checked against the type it holds.
                self.scopes.push(HashMap::new());
                for (param, param_ty) in params.iter().zip(found_params) {
                    if let Some(param_name) = &param.name {
                        self.declare(param_name, param_ty, param.pos, "declared");
                    }
                }
                self.scopes.pop();
                return;
            }
        }
        let (param_types, ret_ty) = self.signature(params, ret, true);
        // A function cannot answer with an accumulator. The rule that would
        // have to hold is that the caller owns it, which is a rule no one
        // checks at the boundary: the callee spent it and the caller still
        // holds the name.
        let _ = self.refuse_where_unownable(&ret_ty, "the answer of a function", expr_pos(body));
        // A declaration the program itself defines spells the types it holds.
        // `never` and a block of `never` are the shapes a runtime table uses
        // for a word it moves without reading, and they accept any type at a
        // call. A function that is not a runtime symbol may not declare one,
        // because a parameter typed `never` would let a caller hand a string to
        // a body that reads it as an int, which is a value of one type read as
        // another.
        for (index, param) in params.iter().enumerate() {
            if spells_wildcard(&param.ty) {
                let spelled = self.resolve_type(&param.ty, false);
                self.diag(
                    Code::WildcardInUserSignature,
                    format!(
                        "parameter {} of `{name}` is spelled {spelled}, which is the shape a runtime table uses for a word it moves without reading",
                        index + 1
                    ),
                    param.pos,
                );
            }
        }
        if let Some(ret) = ret {
            if spells_wildcard(ret) {
                let spelled = self.resolve_type(ret, false);
                self.diag(
                    Code::WildcardInUserSignature,
                    format!(
                        "`{name}` answers {spelled}, which is the shape a runtime table uses for a word it moves without reading"
                    ),
                    expr_pos(body),
                );
            }
        }
        self.scopes.push(HashMap::new());
        for (param, param_ty) in params.iter().zip(param_types.iter()) {
            if let Some(param_name) = &param.name {
                self.declare(param_name, param_ty.clone(), param.pos, "declared");
            }
        }
        // A function body may not read a top-level binding. The frames that
        // hold it sit above the caller's frame at run time, so the read would
        // return whatever memory sits there.
        let body_ty = self.check_expr(body, Ctx::returning(&ret_ty));
        self.scopes.pop();
        let body_pos = expr_pos(body);
        self.require(
            Code::ReturnTypeMismatch,
            &body_ty,
            &ret_ty,
            body_pos,
            format_args!("the body of `{name}` must be {ret_ty}, found {body_ty}"),
        );
    }

    fn check_return(&mut self, value: Option<&Expr>, pos: Pos, ctx: Ctx<'_>) {
        // A return with no value is the unit path. It is allowed only where the
        // function answers unit, because a function that answers a value has
        // nothing to leave with.
        let Some(value) = value else {
            match ctx.ret {
                Some(Type::Unit) => {}
                Some(want) => self.diag(
                    Code::ReturnTypeMismatch,
                    format!(
                        "a bare return leaves a function that answers {want}, and it must answer one"
                    ),
                    pos,
                ),
                None => {}
            }
            return;
        };
        let got = match ctx.ret {
            Some(want) => self.check_expr(value, ctx.expecting(want)),
            None => self.check_expr(value, ctx.untyped()),
        };
        let Some(want) = ctx.ret else {
            return;
        };
        // A function that declares it cannot return must not return a value.
        // The rule that lets a declared `never` accept any type is what a
        // runtime declaration needs for the parameters it moves without reading,
        // and it is exactly wrong here: a path that answers a string was never
        // unreachable, and a caller reads the value as whatever it named.
        let unreachable_return = matches!(want, Type::Never) && !matches!(got, Type::Never);
        if unreachable_return {
            self.diag(
                Code::ReturnTypeMismatch,
                format!("the body of this function cannot return a value, found {got}"),
                pos,
            );
            return;
        }
        self.require(
            Code::ReturnTypeMismatch,
            &got,
            want,
            pos,
            format_args!("the return value must be {want}, found {got}"),
        );
    }

    fn check_expr(&mut self, expr: &Expr, ctx: Ctx<'_>) -> Type {
        match expr {
            Expr::Float { text, pos } => {
                // A literal that names no value the language holds is refused
                // here rather than at the emitter, so a check catches it too.
                if !is_float_literal(text) {
                    self.diag(
                        Code::UnknownName,
                        format!("{text} is not a number this language holds"),
                        *pos,
                    );
                }
                Type::Float
            }
            Expr::Int { .. } => Type::Int,
            Expr::Bool { .. } => Type::Bool,
            // The inner type of a None is unknown until an annotation fixes
            // it, so the checker refuses a None with nothing to fix it against
            // rather than guessing.
            Expr::None { pos } => match ctx.expected {
                Some(Type::Option(inner)) => Type::Option(inner.clone()),
                Some(Type::Never) | None => {
                    self.diag(
                        Code::UnknownTypeName,
                        "`None` carries nothing, and nothing here names what it can hold. Write the type: a `let` annotation such as `let x: Option(int) = None`, a parameter of that type, or the annotation on a block that holds it",
                        *pos,
                    );
                    Type::Never
                }
                Some(other) => {
                    self.diag(
                        Code::AnnotationMismatch,
                        format!("None holds no value and an option of {other} is required here",),
                        *pos,
                    );
                    Type::Never
                }
            },
            Expr::Some { value, pos } => {
                // The payload answers to the type the option is expected to
                // hold, for the mirror of the reason `None` names its payload:
                // a tree written as one expression holds its leaves as `None`
                // two levels down, and the only way the inner `None` learns
                // what it can hold is the field it sits in, which is reached
                // only if the expectation travels this far.
                let inner = match ctx.expected {
                    Some(Type::Option(want)) => self.check_expr(value, ctx.expecting(want)),
                    _ => self.check_expr(value, ctx.untyped()),
                };
                self.refuse_inferred(&inner, "an option's payload", *pos);
                Type::Option(Box::new(inner))
            }
            Expr::Str { .. } => Type::Str,
            Expr::Var { name, pos } => match self.lookup(name) {
                Some(ty) => {
                    let ty = ty.clone();
                    self.read_unownable(name, &ty, *pos, ctx);
                    ty
                }
                None => {
                    self.diag(Code::UnknownName, format!("`{name}` is not declared"), *pos);
                    Type::Never
                }
            },
            Expr::Unary { op, operand, pos } => self.check_unary(*op, operand, *pos, ctx),
            Expr::Binary { op, lhs, rhs, pos } => self.check_binary(*op, lhs, rhs, *pos, ctx),
            // A match runs one of two arms. The subject must be an option, the
            // absent arm binds nothing, and the present arm binds the payload,
            // so the body sees a value of the inner type.
            Expr::Match { subject, arms, pos } => {
                let subject_ty = self.check_expr(subject, ctx.untyped());
                let Type::Option(inner) = subject_ty.clone() else {
                    self.diag(
                        Code::ConditionNotBool,
                        format!("a match needs an option, found {subject_ty}"),
                        *pos,
                    );
                    return Type::Never;
                };
                // A match has one absent arm and one present arm, and the order
                // they are written in does not matter. A match without both of
                // them answers for half the values of its subject, so it is
                // refused here rather than left to the code generator, which
                // would have nothing to run for the missing case.
                let absent = arms.iter().filter(|arm| arm.binding.is_empty()).count();
                let present = arms.iter().filter(|arm| !arm.binding.is_empty()).count();
                if absent != 1 || present != 1 {
                    self.diag(
                        Code::MatchArmsMismatch,
                        format!(
                            "a match needs one absent arm and one present arm, found {absent} absent and {present} present"
                        ),
                        *pos,
                    );
                    return Type::Never;
                }
                let mut result = Type::Never;
                for arm in arms {
                    // The arm sees every scope the match saw, plus one of its
                    // own for the binding. Dropping the outer scopes here would
                    // hide every top-level function.
                    let mut scopes = self.scopes.clone();
                    let mut scope = HashMap::new();
                    if !arm.binding.is_empty() {
                        scope.insert(
                            arm.binding.clone(),
                            Bind {
                                ty: (*inner).clone(),
                                live: true,
                            },
                        );
                    }
                    scopes.push(scope);
                    let outer = std::mem::replace(&mut self.scopes, scopes);
                    let arm_ty = self.check_expr(&arm.body, ctx);
                    self.scopes = outer;
                    result = if matches!(result, Type::Never) {
                        arm_ty
                    } else {
                        result
                    };
                }
                result
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                pos,
            } => self.check_if(cond, then_branch, else_branch.as_deref(), *pos, ctx),
            Expr::Block { stmts, .. } => self.check_block(stmts, ctx),
            Expr::Call { callee, args, pos } => self.check_call(callee, args, *pos, ctx),
            Expr::FieldAccess { object, name, pos } => {
                self.check_field_access(object, name, *pos, ctx)
            }
            Expr::Record {
                fields,
                spread,
                pos,
            } => self.check_record(fields, spread.as_deref(), *pos, ctx),
            Expr::Array { elements, pos } => self.check_array(elements, *pos, ctx),
            // An index reads one element of a block. The object must be an
            // array and the index must be an int, and the answer is the type
            // every element holds.
            Expr::Index { object, index, pos } => self.check_index(object, index, *pos, ctx),
        }
    }

    /// The one-owner rule, read where a name is read.
    ///
    /// An accumulator is read exactly once: by the call that pushes it or
    /// freezes it, or by the function that takes it over. Every other read is
    /// a second name for one block under construction, and two owners is the
    /// bug the hatch must not have.
    ///
    /// The rule is the checker's rather than the type system's, because the
    /// language has no linear types, so a program that slips a second name
    /// past it reaches the runtime's own backstop: a push answers a new cell
    /// and marks the one it was given spent, so a read of a spent cell traps
    /// instead of reading someone else's elements.
    fn read_unownable(&mut self, name: &str, ty: &Type, pos: Pos, ctx: Ctx<'_>) {
        match ty.unaliased() {
            Type::Transient(_) => self.read_transient(name, ty, pos, ctx),
            // A register is the device's, so the two calls that read it are the
            // only positions its name may appear in. A register is not spent by
            // a read -- two reads are two answers, which is the whole reason
            // the type exists -- so the rule carries no state here: a second
            // read is still a read, and a read anywhere else is refused. Without
            // it a register travels into a block through the `never` wildcard a
            // runtime table spells, which is the same leak the accumulator is
            // already closed to.
            Type::Volatile if !ctx.consumes => {
                if let Some(op_pos) = ctx.compared {
                    self.diag(
                        Code::VolatileCompared,
                        "`==` compares two values a device register does not hold, because two reads of it are two different answers",
                        op_pos,
                    );
                } else {
                    self.diag(
                        Code::VolatileNotStorable,
                        format!(
                            "`{name}` holds a device register, and only the two calls that read it may name it"
                        ),
                        pos,
                    );
                }
            }
            _ => {}
        }
    }

    /// The accumulator's own one-owner rule, read where a name is read.
    fn read_transient(&mut self, name: &str, ty: &Type, pos: Pos, ctx: Ctx<'_>) {
        if !matches!(ty.unaliased(), Type::Transient(_)) {
            return;
        }
        let live = self
            .scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .is_some_and(|bind| bind.live);
        if ctx.consumes {
            if live {
                self.consume(name);
                return;
            }
            self.diag(
                Code::TransientConsumed,
                format!("`{name}` holds an accumulator that was already handed on"),
                pos,
            );
            return;
        }
        self.diag(
            if live {
                Code::TransientAliased
            } else {
                Code::TransientConsumed
            },
            if live {
                format!(
                    "`{name}` holds an accumulator, and only the call that pushes or freezes it may read it"
                )
            } else {
                format!("`{name}` holds an accumulator that was already handed on")
            },
            pos,
        );
    }

    /// The accumulator a call was given, checked and spent, with the element
    /// type its cells hold.
    ///
    /// The hand-off is a name read, so the spend happens before the argument
    /// is checked and the read that follows is the hand-off itself. An
    /// argument that is not a plain name carries no hand-off: a name inside a
    /// larger expression is a read of its own, and the accumulator that
    /// expression builds is spent by the call inside it that built it.
    fn transient_argument(&mut self, arg: &Expr, pos: Pos) -> (Type, bool) {
        let hands_over = matches!(arg, Expr::Var { .. });
        let got = self.check_expr(arg, Ctx::new().consuming(hands_over));
        match got.unaliased() {
            Type::Transient(inner) => ((**inner).clone(), true),
            other => {
                self.diag(
                    Code::ArgumentTypeMismatch,
                    format!("argument 1 must be an accumulator, found {other}"),
                    pos,
                );
                (Type::Never, false)
            }
        }
    }

    /// The accumulator's three symbols, typed here rather than by the bridge
    /// table.
    ///
    /// The table spells their shapes with an element type of `never`, because
    /// the element type is the program's and not the runtime's. A call reads
    /// it from the annotation its position carries, from the accumulator the
    /// program built, or from the value the push carries, which is what lets
    /// the checker refuse a string being pushed into an accumulator of ints.
    /// The device register's three symbols, typed here rather than by the
    /// bridge table.
    ///
    /// A register is named by a literal address the compiler approved, and the
    /// list is the whole way a program reaches hardware: an address outside it
    /// is refused rather than dereferenced, and a name that is not a literal is
    /// refused because a value a program computed cannot be shown to be one.
    ///
    /// The register itself is not an int. A read answers an int, a write takes
    /// one, and holding the register under a name is the only thing a program
    /// may do with one, because two names for a register is two names for state
    /// nobody can say.
    fn volatile_call(
        &mut self,
        symbol: &str,
        args: &[Expr],
        pos: Pos,
        ctx: Ctx<'_>,
    ) -> Type {
        let wanted = match symbol {
            "flint_rt_volatile_u64" => 1,
            "flint_rt_volatile_read" => 1,
            _ => 2,
        };
        if args.len() != wanted {
            self.diag(
                Code::ArgumentCountMismatch,
                format!("the call takes {wanted} arguments, found {}", args.len()),
                pos,
            );
            for arg in args {
                let _ = self.check_expr(arg, Ctx::new());
            }
            return Type::Never;
        }
        if symbol == "flint_rt_volatile_u64" {
            // The address is a literal the compiler holds on its list, and the
            // list has exactly one entry: the first byte past guest RAM.
            let Expr::Int { value, .. } = &args[0] else {
                self.diag(
                    Code::VolatileAddressUnapproved,
                    "a device register is named by a literal address the compiler approved, and this argument is not a literal",
                    pos,
                );
                return Type::Never;
            };
            if *value as u64 != crate::volatile::DEVICE_ADDRESS {
                self.diag(
                    Code::VolatileAddressUnapproved,
                    format!(
                        "the address 0x{:x} is not one the compiler approved, and the only one is 0x{:x}",
                        *value as u64, crate::volatile::DEVICE_ADDRESS
                    ),
                    pos,
                );
                return Type::Never;
            }
            return Type::Volatile;
        }
        // A read and a write both take the register itself, which the only
        // other symbol answers. The value a write carries is an int, because
        // that is what a register holds.
        let (found, ok) = self.volatile_argument(&args[0], pos);
        if !ok {
            return Type::Never;
        }
        let _ = found;
        if symbol == "flint_rt_volatile_write" {
            let value = self.check_expr(&args[1], ctx.untyped());
            if !Type::assignable(&value, &Type::Int) {
                self.diag(
                    Code::ArgumentTypeMismatch,
                    format!("argument 2 must be int, found {value}"),
                    expr_pos(&args[1]),
                );
                return Type::Never;
            }
            return Type::Unit;
        }
        Type::Int
    }

    /// Check the argument that names a device register. An accumulator is spent
    /// by the call that reads it, and a register is not: two reads of one
    /// register are two answers, which is the whole reason it exists.
    fn volatile_argument(&mut self, arg: &Expr, pos: Pos) -> (Type, bool) {
        let got = self.check_expr(arg, Ctx::new().consuming(true));
        match got.unaliased() {
            Type::Volatile => (Type::Volatile, true),
            other => {
                self.diag(
                    Code::ArgumentTypeMismatch,
                    format!("argument 1 must be a device register, found {other}"),
                    pos,
                );
                (Type::Never, false)
            }
        }
    }

    fn transient_call(
        &mut self,
        symbol: &str,
        args: &[Expr],
        pos: Pos,
        ctx: Ctx<'_>,
    ) -> Type {
        let wanted = match symbol {
            "flint_rt_transient_new" => 0,
            "flint_rt_transient_push" => 2,
            "flint_rt_transient_freeze" => 1,
            _ => usize::MAX,
        };
        if args.len() != wanted {
            self.diag(
                Code::ArgumentCountMismatch,
                format!("the call takes {wanted} arguments, found {}", args.len()),
                pos,
            );
            for arg in args {
                let _ = self.check_expr(arg, Ctx::new());
            }
            return Type::Never;
        }
        if wanted == 0 {
            // The element type comes from the annotation, and only from the
            // annotation: a program that spells none gets `never`, which is the
            // one spelling the checker is allowed to leave open. The open one
            // closes at the first push, which is where it says what the
            // accumulator holds, and after that the type is fixed.
            let element = match ctx.expected {
                Some(Type::Transient(inner)) => (**inner).clone(),
                _ => Type::Never,
            };
            let _ = self.refuse_where_unownable(&element, "an accumulator's element", pos);
            return Type::Transient(Box::new(element));
        }
        let (element, ok) = self.transient_argument(&args[0], pos);
        if !ok {
            return Type::Never;
        }
        if symbol.ends_with("freeze") {
            // The freeze consumes the accumulator and answers the block it
            // became, with the elements shared rather than copied: nothing can
            // write them again, because the cell is spent.
            return Type::Array(Box::new(element));
        }
        let value = self.check_expr(&args[1], ctx.expecting(&element));
        // An accumulator a program left open takes the type of its first push,
        // so the element is the value's type and not `never`. The wildcard the
        // table spells is a parameter the runtime moves without reading, and
        // this is not that: a program that pushed an int and then a string
        // would freeze a block of strings that a reader takes for ints.
        let element = match &element {
            Type::Never if !matches!(value, Type::Never) => value.clone(),
            _ => element,
        };
        if !Type::assignable(&value, &element) {
            self.diag(
                Code::ArgumentTypeMismatch,
                format!("argument 2 must be {element}, found {value}"),
                expr_pos(&args[1]),
            );
            return Type::Never;
        }
        // An accumulator's element is a position like a block's, for the
        // same reason: the freeze answers one block with those elements,
        // and two owners of a block of state is the shape both the
        // accumulator and the register refuse.
        let _ =
            self.refuse_where_unownable(&element, "an accumulator's element", pos);
        Type::Transient(Box::new(element))
    }

    fn check_unary(&mut self, op: UnOp, operand: &Expr, pos: Pos, ctx: Ctx<'_>) -> Type {
        let operand_ty = self.check_expr(operand, ctx.untyped());
        // The article is spelled out per operator, because only two unary
        // operators exist and each has exactly one operand type.
        // A negation answers with the same type it reads, so a float negates a
        // float. The minimum integer is the one value it cannot read, and the
        // runtime is where that trap lives.
        let (want, code, article) = match op {
            UnOp::Neg if operand_ty == Type::Float => {
                (Type::Float, Code::ArithmeticOperandNotInt, "a")
            }
            UnOp::Neg => (Type::Int, Code::ArithmeticOperandNotInt, "an"),
            UnOp::Not => (Type::Bool, Code::NotOperandNotBool, "a"),
        };
        if !Type::assignable(&operand_ty, &want) {
            self.diag(
                code,
                format!(
                    "`{}` requires {article} {want} operand, found {operand_ty}",
                    op.symbol()
                ),
                pos,
            );
            return Type::Never;
        }
        want
    }

    fn check_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, pos: Pos, ctx: Ctx<'_>) -> Type {
        // A comparison names the type it compares, and the two sides answer with
        // one type between them. The left side is checked first because an
        // annotation on the outside already reached it, and then the right side
        // is checked against the type the left answered, which is what lets
        // `x == None` name the type a bare None cannot.
        let equality = matches!(op, BinOp::Eq | BinOp::NotEq);
        // A comparison names the type it compares, and the two sides answer with
        // one type between them. The side that is a bare None is checked second,
        // because it has no type of its own and takes the other side's, and the
        // side that is not is checked first so there is a type to take.
        let lhs_none = equality && matches!(lhs, Expr::None { .. });
        let rhs_none = equality && matches!(rhs, Expr::None { .. });
        let (first, second) = if lhs_none && !rhs_none {
            (rhs, lhs)
        } else {
            (lhs, rhs)
        };
        let first_ty = if equality {
            self.check_expr(first, ctx.untyped().compared(op, pos))
        } else {
            self.check_expr(first, ctx.untyped())
        };
        let second_ty = match equality {
            true if !lhs_none || !rhs_none => match &first_ty {
                Type::Option(_) => self.check_expr(second, ctx.expecting(&first_ty)),
                _ => self.check_expr(second, ctx.untyped().compared(op, pos)),
            },
            _ => self.check_expr(second, ctx.untyped()),
        };
        let (lhs_ty, rhs_ty) = if lhs_none && !rhs_none {
            (second_ty, first_ty)
        } else {
            (first_ty, second_ty)
        };
        match op {
            // Adding two strings builds a third one, and the result lands in
            // the arena. Every other operator on strings is a comparison.
            // A float holds its own arithmetic, and an int and a float do not
            // mix without a conversion written down, which is what keeps a
            // program from dividing a price by a count and reading a whole
            // number.
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div
                if lhs_ty == Type::Float && rhs_ty == Type::Float =>
            {
                Type::Float
            }
            // Element-wise float array arithmetic builds a new array.
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div
                if is_float_array(&lhs_ty) && is_float_array(&rhs_ty) =>
            {
                Type::Array(Box::new(Type::Float))
            }
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::Eq | BinOp::NotEq
                if lhs_ty == Type::Float && rhs_ty == Type::Float =>
            {
                Type::Bool
            }
            // Element-wise float array comparison builds a bool array.
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq | BinOp::Eq | BinOp::NotEq
                if is_float_array(&lhs_ty) && is_float_array(&rhs_ty) =>
            {
                Type::Array(Box::new(Type::Bool))
            }
            BinOp::Add if lhs_ty == Type::Str && rhs_ty == Type::Str => Type::Str,
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                if !Type::assignable(&lhs_ty, &Type::Int) || !Type::assignable(&rhs_ty, &Type::Int)
                {
                    self.diag(
                        Code::ArithmeticOperandNotInt,
                        format!(
                            "`{}` requires int operands, found {lhs_ty} and {rhs_ty}",
                            op.symbol()
                        ),
                        pos,
                    );
                    return Type::Never;
                }
                Type::Int
            }
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq
                if lhs_ty == Type::Str && rhs_ty == Type::Str =>
            {
                Type::Bool
            }
            BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                if !Type::assignable(&lhs_ty, &Type::Int) || !Type::assignable(&rhs_ty, &Type::Int)
                {
                    self.diag(
                        Code::ComparisonOperandNotInt,
                        format!(
                            "`{}` requires int operands, found {lhs_ty} and {rhs_ty}",
                            op.symbol()
                        ),
                        pos,
                    );
                    return Type::Never;
                }
                Type::Bool
            }
            // Two registers compare two moments, and two reads of one register
            // are two answers, so a comparison is refused rather than answered
            // with a number that changes under the program.
            BinOp::Eq | BinOp::NotEq
                if matches!(lhs_ty.unaliased(), Type::Volatile)
                    || matches!(rhs_ty.unaliased(), Type::Volatile) =>
            {
                self.diag(
                    Code::VolatileCompared,
                    format!(
                        "`{}` compares two values a device register does not hold, because two reads of it are two different answers",
                        op.symbol()
                    ),
                    pos,
                );
                Type::Never
            }
            // Two accumulators compare two addresses. The emitter refuses that
            // for a block, a record, and an option, because comparing two
            // immutable copies by address would be a lie, and a block under
            // construction is the same lie one word smaller.
            BinOp::Eq | BinOp::NotEq
                if matches!(lhs_ty.unaliased(), Type::Transient(_))
                    || matches!(rhs_ty.unaliased(), Type::Transient(_)) =>
            {
                self.diag(
                    Code::TransientAliased,
                    format!(
                        "`{}` compares two accumulators, and two blocks under construction are two addresses rather than two values",
                        op.symbol()
                    ),
                    pos,
                );
                Type::Never            }
            BinOp::Eq | BinOp::NotEq => {
                if lhs_ty != Type::Never && rhs_ty != Type::Never && lhs_ty != rhs_ty {
                    self.diag(
                        Code::EqualityOperandMismatch,
                        format!(
                            "`{}` requires the same type on both sides, found {lhs_ty} and {rhs_ty}",
                            op.symbol()
                        ),
                        pos,
                    );
                    return Type::Never;
                }
                Type::Bool
            }
        }
    }

    fn check_if(
        &mut self,
        cond: &Expr,
        then_branch: &Expr,
        else_branch: Option<&Expr>,
        pos: Pos,
        ctx: Ctx<'_>,
    ) -> Type {
        let cond_ty = self.check_expr(cond, ctx.untyped());
        if !Type::assignable(&cond_ty, &Type::Bool) {
            self.diag(
                Code::ConditionNotBool,
                format!("the condition of an `if` must be bool, found {cond_ty}"),
                expr_pos(cond),
            );
        }
        // The arms are two paths, so what one of them spends the other did
        // not. The snapshot comes back after each arm.
        let taken = self.snapshot_live();
        let then_ty = self.check_expr(then_branch, ctx);
        self.restore_live(&taken);
        // An `if` with no `else` produces no value.
        let Some(else_branch) = else_branch else {
            return Type::Unit;
        };
        let else_ty = self.check_expr(else_branch, ctx);
        self.restore_live(&taken);
        // A branch that ends in `return` never reaches the join, so the other
        // branch decides the type of the whole expression.
        if then_ty == Type::Never {
            return else_ty;
        }
        if else_ty == Type::Never {
            return then_ty;
        }
        if then_ty == else_ty {
            return then_ty;
        }
        self.diag(
            Code::BranchTypeMismatch,
            format!("`if` branches have different types, {then_ty} and {else_ty}"),
            pos,
        );
        Type::Never
    }

    fn check_call(&mut self, callee: &Expr, args: &[Expr], pos: Pos, ctx: Ctx<'_>) -> Type {
        // The accumulator's three symbols are typed here, because the element
        // type is the program's and the bridge table cannot spell it. The
        // name is matched before anything else, so a program that declares
        // one of them gets the checker's answer rather than the declaration's.
        if let Expr::Var { name, .. } = callee {
            if matches!(
                name.as_str(),
                "flint_rt_transient_new"
                    | "flint_rt_transient_push"
                    | "flint_rt_transient_freeze"
            ) {
                return self.transient_call(name, args, pos, ctx);
            }
            // The three names the checker types itself, matched exactly. A
            // prefix here would hijack a name a program wrote of its own, and
            // the spec is plain that an identifier beginning `flint_rt_` which
            // the table does not hold is a user name.
            if matches!(
                name.as_str(),
                "flint_rt_volatile_u64"
                    | "flint_rt_volatile_read"
                    | "flint_rt_volatile_write"
            ) {
                return self.volatile_call(name, args, pos, ctx);
            }
        }
        let callee_ty = self.check_expr(callee, ctx.untyped());
        let (params, ret) = match callee_ty {
            Type::Fn(params, ret) => (params, ret),
            Type::Never => {
                for arg in args {
                    self.check_expr(arg, ctx.untyped());
                }
                return Type::Never;
            }
            other => {
                self.diag(
                    Code::CallNotFunction,
                    format!("the callee must be a function, found {other}"),
                    pos,
                );
                for arg in args {
                    self.check_expr(arg, ctx.untyped());
                }
                return Type::Never;
            }
        };
        if params.len() != args.len() {
            self.diag(
                Code::ArgumentCountMismatch,
                format!(
                    "the call takes {} arguments, found {}",
                    params.len(),
                    args.len()
                ),
                pos,
            );
            for arg in args {
                self.check_expr(arg, ctx.untyped());
            }
            return Type::Never;
        }
        let mut failed = false;
        for (index, (arg, param_ty)) in args.iter().zip(params.iter()).enumerate() {
            // A parameter that holds an accumulator takes it over, so the
            // hand-off is the name in this position and nothing wider. A name
            // inside a larger expression is a read of its own, and the
            // one-owner rule refuses it.
            let hands_over = matches!(param_ty.unaliased(), Type::Transient(_))
                && matches!(arg, Expr::Var { .. });
            let got = self.check_expr(arg, ctx.expecting(param_ty).consuming(hands_over));
            let pos = expr_pos(arg);
            let matched = self.require(
                Code::ArgumentTypeMismatch,
                &got,
                param_ty,
                pos,
                format_args!("argument {} must be {param_ty}, found {got}", index + 1),
            );
            if !matched {
                failed = true;
            }
        }
        if failed {
            return Type::Never;
        }
        *ret
    }

    /// `let Some(x) = init else { block }`.
    ///
    /// The initializer must answer an option. The name is bound to the payload
    /// in the block's own scope, so the statements that follow read it. The
    /// else block is checked with the name unbound, so a block that reads the
    /// payload is refused rather than reading a word nobody wrote.
    ///
    /// The else block has to leave. It ends in a return, which is the only way
    /// a Flint program leaves a path on which the name is still unbound.
    fn check_let_some(
        &mut self,
        name: &str,
        init: &Expr,
        otherwise: &[Stmt],
        pos: Pos,
        ctx: Ctx<'_>,
    ) {
        let got = self.check_expr(init, ctx.untyped());
        let payload = match &got {
            Type::Option(inner) => (**inner).clone(),
            _ => {
                self.diag(
                    Code::AnnotationMismatch,
                    format!("a `let Some` reads an option, and {got} is not one"),
                    pos,
                );
                Type::Never
            }
        };
        // The else block runs only when the option holds nothing, so the
        // snapshot comes back after it either.
        let taken = self.snapshot_live();
        self.scopes.push(HashMap::new());
        for stmt in otherwise {
            self.check_stmt(stmt, ctx.untyped());
        }
        self.scopes.pop();
        self.restore_live(&taken);
        if !matches!(otherwise.last(), Some(Stmt::Return { .. })) {
            self.diag(
                Code::AnnotationMismatch,
                "the else block of a `let Some` must end in a return, because the name it binds is unbound on that path",
                pos,
            );
        }
        self.declare(name, payload, pos, "declared");
    }

    fn check_field_access(&mut self, object: &Expr, name: &str, pos: Pos, ctx: Ctx<'_>) -> Type {
        let object_ty = self.check_expr(object, ctx.untyped()).unaliased().clone();
        match object_ty.fields() {
            Some(fields) => match fields.iter().find(|field| field.name == name) {
                Some(field) => field.ty.clone(),
                None => {
                    self.diag(
                        Code::UnknownField,
                        format!("`{name}` is not a field of {object_ty}"),
                        pos,
                    );
                    Type::Never
                }
            },
            None if object_ty == Type::Never => Type::Never,
            None => {
                self.diag(
                    Code::FieldAccessNotRecord,
                    format!("field access requires a record, found {object_ty}"),
                    pos,
                );
                Type::Never
            }
        }
    }

    /// A block of values. Every element must hold the same type, and an empty
    /// block takes its element type from what the annotation says, because an
    /// empty literal has nothing to infer from.
    fn check_array(&mut self, elements: &[Expr], pos: Pos, ctx: Ctx<'_>) -> Type {
        let mut element: Option<Type> = None;
        // The first element is checked against the element type the annotation
        // names, because a block literal's own shape comes from where it is
        // going and not only from what it holds. A record nested inside one
        // needs that to fill a field of its own.
        let wanted = ctx.expected.and_then(|ty| match ty {
            Type::Array(inner) => Some(&**inner),
            _ => None,
        });
        // A `None` is skipped until some other element names the type, so a
        // block of options infers from whichever element carries one. The
        // skipped ones are checked afterwards, against the type their block
        // settled on.
        let mut deferred: Vec<&Expr> = Vec::new();
        for item in elements {
            if element.is_none() && wanted.is_none() && matches!(item, Expr::None { .. }) {
                deferred.push(item);
                continue;
            }
            let found = match &element {
                Some(want) => self.check_expr(item, ctx.expecting(want)),
                None => match wanted {
                    Some(want) => self.check_expr(item, ctx.expecting(want)),
                    None => self.check_expr(item, ctx.untyped()),
                },
            };
            match &element {
                Some(want) => {
                    if !Type::assignable(&found, want) {
                        self.diag(
                            Code::ArrayElementTypeMismatch,
                            format!("one block holds one type, found {want} and {found}"),
                            pos,
                        );
                        return Type::Never;
                    }
                }
                None => element = Some(found),
            }
        }
        if let Some(found) = &element {
            for item in &deferred {
                let got = self.check_expr(item, ctx.expecting(found));
                if !Type::assignable(&got, found) {
                    self.diag(
                        Code::ArrayElementTypeMismatch,
                        format!("one block holds one type, found {found} and {got}"),
                        pos,
                    );
                    return Type::Never;
                }
            }
        }
        let inner = match element {
            Some(found) => {
                self.refuse_inferred(&found, "a block's element", pos);
                found
            }
            // An empty block is only a shape until an annotation fills it.
            None => match ctx.expected {
                Some(Type::Array(inner)) => (**inner).clone(),
                _ => {
                    self.diag(
                        Code::AnnotationMismatch,
                        "an empty block needs a type, as in `let xs: [int] = []`",
                        pos,
                    );
                    Type::Never
                }
            },
        };
        Type::Array(Box::new(inner))
    }

    /// One element of a block, read by index.
    fn check_index(&mut self, object: &Expr, index: &Expr, pos: Pos, ctx: Ctx<'_>) -> Type {
        let object_ty = self.check_expr(object, ctx.untyped());
        let index_ty = self.check_expr(index, ctx.untyped());
        if !Type::assignable(&index_ty, &Type::Int) {
            self.diag(
                Code::IndexNotAnInt,
                format!("an index must be an int, found {index_ty}"),
                pos,
            );
            return Type::Never;
        }
        match object_ty {
            Type::Array(inner) => (*inner).clone(),
            // An index on a record or a string has no block behind it, so it is
            // refused rather than read as something else.
            other => {
                self.diag(
                    Code::IndexNotOnArray,
                    format!("an index reads a block, and {other} is not one"),
                    pos,
                );
                Type::Never
            }
        }
    }

    fn check_record(
        &mut self,
        fields: &[Field],
        spread: Option<&Expr>,
        pos: Pos,
        ctx: Ctx<'_>,
    ) -> Type {
        let wanted = ctx
            .expected
            .and_then(|ty| ty.fields().map(|fields| fields.to_vec()));
        let mut inferred: Vec<RecordField> = Vec::new();
        let mut names: Vec<&str> = Vec::new();
        let mut base_names: Vec<String> = Vec::new();
        let mut failed = false;

        // A spread carries the fields the literal does not name. The base is
        // checked against the same expected record the literal answers to, so
        // every field it contributes is verified by its own value rather than
        // assumed. A base that is not a record has no fields to contribute.
        if let Some(base) = spread {
            let base_ty = self.check_expr(base, ctx).unaliased().clone();
            if base_ty.fields().is_none() {
                self.diag(
                    Code::FieldAccessNotRecord,
                    format!("a record literal spreads a record, and {base_ty} is not one"),
                    pos,
                );
                failed = true;
            }
            let base_fields: Vec<RecordField> = base_ty
                .fields()
                .map(|found| found.to_vec())
                .unwrap_or_default();
            for field in &base_fields {
                // The base's order is kept, so a field the literal names holds
                // its position and its value comes from the literal below.
                if !base_names.contains(&field.name) {
                    inferred.push(field.clone());
                    base_names.push(field.name.clone());
                }
            }
        }
        for field in fields {
            if names.contains(&field.name.as_str()) && !base_names.contains(&field.name) {
                self.diag(
                    Code::DuplicateRecordField,
                    format!("field `{}` appears twice in one record literal", field.name),
                    field.pos,
                );
                failed = true;
                continue;
            }
            names.push(&field.name);
            let want = wanted.as_ref().and_then(|wanted| {
                wanted
                    .iter()
                    .find(|f| f.name == field.name)
                    .map(|f| f.ty.clone())
            });
            let got = match &want {
                Some(want) => self.check_expr(&field.value, ctx.expecting(want)),
                None => self.check_expr(&field.value, ctx.untyped()),
            };
            match want {
                Some(want) => {
                    if !Type::assignable(&got, &want) {
                        self.diag(
                            Code::RecordFieldMismatch,
                            format!("field `{}` must be {want}, found {got}", field.name),
                            field.pos,
                        );
                        failed = true;
                    } else {
                        inferred.push(RecordField {
                            name: field.name.clone(),
                            ty: got,
                        });
                    }
                }
                None => {
                    if wanted.is_some() {
                        self.diag(
                            Code::RecordExtraField,
                            format!("`{}` is not a field of the expected record", field.name),
                            field.pos,
                        );
                        failed = true;
                    } else {
                        inferred.push(RecordField {
                            name: field.name.clone(),
                            ty: got,
                        });
                    }
                }
            }
        }
        if let Some(wanted) = &wanted {
            for want in wanted {
                // A field the spread carries is present, so the walk asks the
                // base names as well as the literal's own.
                let present =
                    names.contains(&want.name.as_str()) || base_names.contains(&want.name);
                if !present {
                    self.diag(
                        Code::RecordMissingField,
                        format!("the record is missing field `{}`", want.name),
                        pos,
                    );
                    failed = true;
                }
            }
        }
        if failed {
            return Type::Never;
        }
        // A field the literal names and the base carries appears twice, once
        // from each walk, and the literal's answer is the later one. Keeping the
        // last entry also keeps the base's order, because the base pushed first.
        let mut unique: Vec<RecordField> = Vec::new();
        for field in inferred {
            unique.retain(|seen| seen.name != field.name);
            unique.push(field);
        }
        // Every field of the literal is a position, and a position is where a
        // value that must have one owner cannot travel. The literal's own
        // fields and the base's both count, because a spread copies the base,
        // so the literal's own position is the one a base field reports with.
        for field in &unique {
            self.refuse_inferred(&field.ty, "a record's field", pos);
        }
        record(unique)
    }

    /// Report that a value does not have the type its position demands. A
    /// record against a record is reported field by field, so the message
    /// names the field instead of the whole type. Returns true when the value
    /// matched.
    fn require(
        &mut self,
        code: Code,
        got: &Type,
        want: &Type,
        pos: Pos,
        msg: fmt::Arguments<'_>,
    ) -> bool {
        if Type::assignable(got, want) {
            return true;
        }
        if self.mismatch_record_fields(got, want, pos) {
            return false;
        }
        self.diag(code, msg.to_string(), pos);
        false
    }

    /// Report the field-level reason a record cannot stand in for another. Used
    /// where a record value arrives without a literal to point at.
    fn mismatch_record_fields(&mut self, got: &Type, want: &Type, pos: Pos) -> bool {
        let got = got.unaliased();
        let want = want.unaliased();
        let (Some(got_fields), Some(want_fields)) = (got.fields(), want.fields()) else {
            return false;
        };
        let mut reported = false;
        for want in want_fields {
            match got_fields.iter().find(|field| field.name == want.name) {
                Some(field) => {
                    if !Type::assignable(&field.ty, &want.ty) {
                        self.diag(
                            Code::RecordFieldMismatch,
                            format!(
                                "field `{}` must be {}, found {}",
                                want.name, want.ty, field.ty
                            ),
                            pos,
                        );
                        reported = true;
                    }
                }
                None => {
                    self.diag(
                        Code::RecordMissingField,
                        format!("the record is missing field `{}`", want.name),
                        pos,
                    );
                    reported = true;
                }
            }
        }
        for field in got_fields {
            if !want_fields.iter().any(|want| want.name == field.name) {
                self.diag(
                    Code::RecordExtraField,
                    format!("the record has no field `{}`", field.name),
                    pos,
                );
                reported = true;
            }
        }
        reported
    }

    /// The parameter types and the return type of a declaration.
    fn signature(
        &mut self,
        params: &[Param],
        ret: Option<&TypeExpr>,
        report: bool,
    ) -> (Vec<Type>, Type) {
        let param_types = params
            .iter()
            .map(|param| self.resolve_type(&param.ty, report))
            .collect();
        let ret_ty = match ret {
            Some(ret) => self.resolve_type(ret, report),
            None => Type::Unit,
        };
        (param_types, ret_ty)
    }

    fn resolve_type(&mut self, ty: &TypeExpr, report: bool) -> Type {
        match self.resolve_type_checked(ty, report) {
            Some(ty) => ty,
            None => Type::Never,
        }
    }

    /// Resolve the type a position holds, refusing an accumulator there.
    ///
    /// An accumulator is one owner's, and a position that stores it inside
    /// another value is a second owner: a block of accumulators is a block of
    /// blocks somebody else may hand on, and a record field or an option is
    /// the same leak one word smaller. The annotation a `let` writes and the
    /// parameter a function declares are the two positions whose owner is
    /// known, so those resolve the plain way and everything else goes through
    /// here.
    fn resolve_inner(&mut self, ty: &TypeExpr, what: &str, report: bool) -> Option<Type> {
        let resolved = self.resolve_type_checked(ty, report);
        if let Some(found) = &resolved {
            if report {
                let _ = self.refuse_where_unownable(found, what, type_pos(ty));
            }
        }
        resolved
    }

    /// The same refusal, at a position a type was *inferred* into.
    ///
    /// An annotation is not the only way a type reaches a stored position: a
    /// record literal's unnamed field, a block literal's element, and an
    /// option's payload all carry whatever their expression answered with, and
    /// that value is a position the program did not have to write. The rule is
    /// the same for both, so it is applied in both places.
    fn refuse_inferred(&mut self, ty: &Type, what: &str, pos: Pos) {
        let _ = self.refuse_where_unownable(ty, what, pos);
    }

    /// Refuse a value a program may hold under a name and nowhere else, in a
    /// position whose owner is nobody's. Answers true when it reported.
    ///
    /// An accumulator is one owner's, and a register is the device's, so
    /// neither travels into a position that stores it. Both are refused in the
    /// same places -- a function's answer, a record's field, and a block's
    /// element -- and for the same reason: the position holds a second name for
    /// state one owner was supposed to hold.
    fn refuse_where_unownable(&mut self, ty: &Type, what: &str, pos: Pos) -> bool {
        match ty.unaliased() {
            Type::Transient(_) => {
                self.diag(
                    Code::TransientNotStorable,
                    format!("an accumulator cannot be {what}, because only one owner may hold it"),
                    pos,
                );
                true
            }
            Type::Volatile => {
                self.diag(
                    Code::VolatileNotStorable,
                    format!("a device register cannot be {what}, because the register is the device's and not the program's"),
                    pos,
                );
                true
            }
            _ => false,
        }
    }

    /// Resolve a type expression. `None` means the annotation is not a type at
    /// all, so the caller must not compare a value against it.
    fn resolve_type_checked(&mut self, ty: &TypeExpr, report: bool) -> Option<Type> {
        match ty {
            TypeExpr::Name { name, pos } => {
                if let Some(builtin) = builtin(name) {
                    return Some(builtin);
                }
                // A declaration that refers to itself is cut here rather than
                // unfolded, and the cut is the declaration's name. The name is
                // the type: two of them are equal when they name the same
                // declaration, and a reader that wants the fields asks the
                // declaration for them.
                if self.resolving.iter().any(|open| open == name) {
                    // A placeholder whose body is never read. The declaration
                    // is joined to itself once its body is fully resolved, and
                    // every placeholder with this name is replaced there.
                    return Some(Type::Alias {
                        name: name.clone(),
                        body: Arc::new(crate::types::AliasBody::default()),
                    });
                }
                if let Some(found) = self.aliases.get(name) {
                    return Some(found.clone());
                }
                if report {
                    self.diag(
                        Code::UnknownTypeName,
                        format!("`{name}` is not a type name"),
                        *pos,
                    );
                }
                None
            }
            TypeExpr::Array { inner, .. } => Some(Type::Array(Box::new(
                self.resolve_inner(inner, "a block's element", report)
                    .unwrap_or(Type::Never),
            ))),
            TypeExpr::Option { inner, .. } => Some(Type::Option(Box::new(
                self.resolve_inner(inner, "an option", report)
                    .unwrap_or(Type::Never),
            ))),
            TypeExpr::Transient { inner, .. } => {
                let element = self.resolve_type_checked(inner, report);
                let element = element.unwrap_or(Type::Never);
                // An accumulator's element is a position like a block's, for
                // the same reason: the freeze answers one block with those
                // elements, and two owners of a block of state is the shape
                // both the accumulator and the register refuse. Pass one is
                // quiet, because it only collects the shape.
                if report {
                    let _ = self.refuse_where_unownable(
                        &element,
                        "an accumulator's element",
                        type_pos(ty),
                    );
                }
                Some(Type::Transient(Box::new(element)))
            }
            TypeExpr::Record { fields, .. } => {
                let mut resolved: Vec<RecordField> = Vec::new();
                for field in fields {
                    let field_ty = self.resolve_inner(&field.ty, "a record's field", report);
                    let field_ty = field_ty?;
                    if resolved.iter().any(|seen| seen.name == field.name) {
                        if report {
                            self.diag(
                                Code::DuplicateRecordField,
                                format!("field `{}` appears twice in one type", field.name),
                                field.pos,
                            );
                        }
                        continue;
                    }
                    resolved.push(RecordField {
                        name: field.name.clone(),
                        ty: field_ty,
                    });
                }
                Some(record(resolved))
            }
            TypeExpr::Fn { params, ret, .. } => {
                let mut param_types = Vec::new();
                for param in params {
                    param_types.push(self.resolve_type_checked(&param.ty, report)?);
                }
                let ret_ty = match ret {
                    Some(ret) => self.resolve_type_checked(ret, report)?,
                    None => Type::Unit,
                };
                Some(Type::function(param_types, ret_ty))
            }
        }
    }

    /// Bind a name in the innermost scope, or report that it is taken.
    fn declare(&mut self, name: &str, ty: Type, pos: Pos, claim: &str) {
        let taken = match self.scopes.last_mut() {
            Some(scope) => scope
                .insert(name.to_string(), Bind { ty, live: true })
                .is_some(),
            None => false,
        };
        if taken {
            self.diag(
                Code::DuplicateLet,
                format!("`{name}` is already {claim} in this scope"),
                pos,
            );
        }
    }

    fn lookup(&self, name: &str) -> Option<&Type> {
        if let Some(found) = self.scopes.iter().rev().find_map(|scope| scope.get(name)) {
            return Some(&found.ty);
        }
        // A runtime symbol answers with the signature the table carries, so a
        // program does not have to write the declaration out to call it.
        self.bridge.get(name)
    }

    /// The liveness of every accumulator, as a snapshot a branch can undo.
    ///
    /// The checker is not path sensitive, and the rule is deliberately not
    /// asked to be. An accumulator spent inside one arm of an `if` is not
    /// spent on the other arm, and it is not spent at all when the arm did
    /// not run, so the liveness a branch ends with is the liveness it started
    /// with. A program that hands the same accumulator on twice, once down
    /// each of two paths, is a program the runtime's backstop stops: a push
    /// marks the cell it was given spent, and the second hand-off reaches a
    /// trap rather than another owner's elements.
    fn snapshot_live(&self) -> Vec<Vec<(String, bool)>> {
        self.scopes
            .iter()
            .map(|scope| {
                scope
                    .iter()
                    .map(|(name, bind)| (name.clone(), bind.live))
                    .collect()
            })
            .collect()
    }

    /// Put back a snapshot the same scopes took, for the bindings that survive.
    fn restore_live(&mut self, saved: &[Vec<(String, bool)>]) {
        for (scope, entries) in self.scopes.iter_mut().zip(saved) {
            for (name, live) in entries {
                if let Some(bind) = scope.get_mut(name) {
                    bind.live = *live;
                }
            }
        }
    }

    /// Spend the accumulator a name holds, if the name holds one.
    ///
    /// The spend reaches the scope the binding is in, which is not always the
    /// innermost one: a top-level accumulator handed to a function is spent for
    /// the rest of the program, because the cell it named is spent.
    fn consume(&mut self, name: &str) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(bind) = scope.get_mut(name) {
                bind.live = false;
                return;
            }
        }
    }

    fn diag(&mut self, code: Code, msg: impl Into<String>, pos: Pos) {
        self.diags.push(Diagnostic {
            code,
            msg: msg.into(),
            pos,
        });
    }

    /// Require an int where a position demands one.
    fn require_int(&mut self, got: &Type, expr: &Expr, what: &str) {
        if !matches!(got, Type::Int | Type::Never) {
            self.diag(
                Code::ArithmeticOperandNotInt,
                format!("{what} must be an int, found {got}"),
                expr_pos(expr),
            );
        }
    }
}

/// The type names the language spells in source.
fn builtin(name: &str) -> Option<Type> {
    Some(match name {
        "int" => Type::Int,
        "bool" => Type::Bool,
        // Flint spells the string type `string`, and so does its type checker.
        "string" => Type::Str,
        "unit" => Type::Unit,
        "float" => Type::Float,
        "never" => Type::Never,
        // The name a program spells a device register with. It is a name and
        // nothing else: a program cannot spell its address, only a literal the
        // compiler approved.
        "volatile" => Type::Volatile,
        _ => return None,
    })
}

/// The position a type expression begins at, for a diagnostic about the whole
/// annotation.
fn type_pos(ty: &TypeExpr) -> Pos {
    match ty {
        TypeExpr::Name { pos, .. } | TypeExpr::Array { pos, .. } | TypeExpr::Option { pos, .. } => *pos,
        TypeExpr::Transient { pos, .. } => *pos,
        TypeExpr::Record { pos, .. } | TypeExpr::Fn { pos, .. } => *pos,
    }
}

/// The position of an expression, for a diagnostic about the whole expression.
fn expr_pos(expr: &Expr) -> Pos {
    match expr {
        Expr::Float { pos, .. }
        | Expr::Int { pos, .. }
        | Expr::Bool { pos, .. }
        | Expr::None { pos, .. }
        | Expr::Some { pos, .. }
        | Expr::Match { pos, .. }
        | Expr::Str { pos, .. }
        | Expr::Var { pos, .. }
        | Expr::Unary { pos, .. }
        | Expr::Binary { pos, .. }
        | Expr::Call { pos, .. }
        | Expr::FieldAccess { pos, .. }
        | Expr::Record { pos, .. }
        | Expr::Index { pos, .. }
        | Expr::Array { pos, .. }
        | Expr::If { pos, .. }
        | Expr::Block { pos, .. } => *pos,
    }
}

/// Whether a decimal text names a value the language holds: finite, and zero
// with one sign.
fn is_float_literal(text: &str) -> bool {
    match text.parse::<f64>() {
        Ok(value) => value.is_finite() && !(value == 0.0 && value.is_sign_negative()),
        Err(_) => false,
    }
}

// A signature spelled out for a diagnostic, as a Flint declaration writes it.
struct Spell<'a> {
    params: &'a [Type],
    ret: &'a Type,
}

impl<'a> std::fmt::Display for Spell<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "(")?;
        for (index, param) in self.params.iter().enumerate() {
            if index > 0 {
                write!(f, ", ")?;
            }
            write!(f, "{param}")?;
        }
        write!(f, ") => {}", self.ret)
    }
}
