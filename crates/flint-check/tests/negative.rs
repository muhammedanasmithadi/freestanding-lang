//! One row per construct the language bans or the checker rejects.
//!
//! Each row names the code the rule demands and the position the rule points
//! at. The expected position comes from the rule, not from what the checker
//! happens to print, so a row that points at a nearby token fails here.

use std::fs;
use std::path::Path;

use flint_check::{check_program, Code};
use flint_syntax::parse_source;

/// One banned or wrong construct: the source, the code the rule demands, the
/// position the rule points at, and the rule in words.
struct Case {
    src: &'static str,
    code: Code,
    line: u32,
    col: u32,
    why: &'static str,
}

const NEGATIVE_CASES: &[Case] = &[
    Case {
        src: "let a = nope;",
        code: Code::UnknownName,
        line: 1,
        col: 9,
        why: "the initializer names a value nobody declared",
    },
    Case {
        src: "let a = 1;\nlet a = 2;",
        code: Code::DuplicateLet,
        line: 2,
        col: 1,
        why: "a second `let` binds a name the same scope already holds",
    },
    Case {
        src: "let a: Nope = 1;",
        code: Code::UnknownTypeName,
        line: 1,
        col: 8,
        why: "the annotation names a type that does not exist",
    },
    Case {
        src: "fn f(a: Nope): int { return 1; }",
        code: Code::UnknownTypeName,
        line: 1,
        col: 9,
        why: "the parameter names a type that does not exist",
    },
    Case {
        src: "let acc: transient(int) = flint_rt_transient_new();\nlet other = acc;",
        code: Code::TransientAliased,
        line: 2,
        col: 13,
        why: "a second name for an accumulator is two owners for one block",
    },
    Case {
        src: "let acc: transient(int) = flint_rt_transient_new();\nlet grown = flint_rt_transient_push(acc, 1);\nlet more = flint_rt_transient_push(acc, 2);",
        code: Code::TransientConsumed,
        line: 3,
        col: 36,
        why: "a read of an accumulator a push already spent",
    },
    Case {
        src: "fn make(): transient(int) { return flint_rt_transient_new(); }",
        code: Code::TransientNotStorable,
        line: 1,
        col: 27,
        why: "a function may not answer with an accumulator",
    },
    Case {
        src: "type Box = { reg: volatile };",
        code: Code::VolatileNotStorable,
        line: 1,
        col: 19,
        why: "a record may not hold a device register in a field",
    },
    Case {
        src: "fn make(): volatile { return flint_rt_volatile_u64(67108864); }",
        code: Code::VolatileNotStorable,
        line: 1,
        col: 21,
        why: "a function may not answer with a device register",
    },
    Case {
        src: "let reg: volatile = flint_rt_volatile_u64(67108864);\nlet xs: [volatile] = [reg];",
        code: Code::VolatileNotStorable,
        line: 2,
        col: 10,
        why: "a block may not hold a device register in an element",
    },
    Case {
        src: "let reg: volatile = flint_rt_volatile_u64(83886080);",
        code: Code::VolatileAddressUnapproved,
        line: 1,
        col: 42,
        why: "an address the compiler did not approve is refused",
    },
    Case {
        src: "fn pick(): int { return 67108864; }\nlet reg: volatile = flint_rt_volatile_u64(pick());",
        code: Code::VolatileAddressUnapproved,
        line: 2,
        col: 42,
        why: "a register is named by a literal and not by a value",
    },
    Case {
        src: "let a: volatile = flint_rt_volatile_u64(67108864);\nlet b: volatile = flint_rt_volatile_u64(67108864);\nlet c = a == b;",
        code: Code::VolatileCompared,
        line: 3,
        col: 11,
        why: "two registers compare two moments rather than two values",
    },
    Case {
        src: "type Box = { acc: transient(int) };",
        code: Code::TransientNotStorable,
        line: 1,
        col: 19,
        why: "a record may not hold an accumulator in a field",
    },
    Case {
        src: "let acc: transient(int) = flint_rt_transient_new();\nlet xs: [transient(int)] = [acc];",
        code: Code::TransientNotStorable,
        line: 2,
        col: 10,
        why: "a block may not hold an accumulator in an element",
    },
    Case {
        src: "let a = if 1 { 2 } else { 3 };",
        code: Code::ConditionNotBool,
        line: 1,
        col: 12,
        why: "the condition of the `if` is an int",
    },
    Case {
        src: "let a = !1;",
        code: Code::NotOperandNotBool,
        line: 1,
        col: 9,
        why: "the operand of `!` is an int",
    },
    Case {
        src: "let a = 1 + true;",
        code: Code::ArithmeticOperandNotInt,
        line: 1,
        col: 11,
        why: "the right operand of `+` is a bool",
    },
    Case {
        src: "let a = -true;",
        code: Code::ArithmeticOperandNotInt,
        line: 1,
        col: 9,
        why: "the operand of unary `-` is a bool",
    },
    Case {
        src: "let a = true < false;",
        code: Code::ComparisonOperandNotInt,
        line: 1,
        col: 14,
        why: "the operands of `<` are bools",
    },
    Case {
        src: "let a = 1 == \"x\";",
        code: Code::EqualityOperandMismatch,
        line: 1,
        col: 11,
        why: "the two sides of `==` have different types",
    },
    Case {
        src: "let a: { x: int, y: int } = { x: 1 };",
        code: Code::RecordMissingField,
        line: 1,
        col: 29,
        why: "the record literal leaves out a field the type declares",
    },
    Case {
        src: "let a: { x: int } = { x: 1, y: 2 };",
        code: Code::RecordExtraField,
        line: 1,
        col: 29,
        why: "the record literal names a field the type does not declare",
    },
    Case {
        src: "let a: { x: int } = { x: true };",
        code: Code::RecordFieldMismatch,
        line: 1,
        col: 23,
        why: "the field value is a bool where the type declares an int",
    },
    Case {
        src: "let a = { x: 1, x: 2 };",
        code: Code::DuplicateRecordField,
        line: 1,
        col: 17,
        why: "the record literal names one field twice",
    },
    Case {
        src: "let a = 1.y;",
        code: Code::FieldAccessNotRecord,
        line: 1,
        col: 10,
        why: "field access on an int",
    },
    Case {
        src: "let p = { x: 1 };\nlet a = p.y;",
        code: Code::UnknownField,
        line: 2,
        col: 10,
        why: "the record has no field of that name",
    },
    Case {
        src: "let a = 1(2);",
        code: Code::CallNotFunction,
        line: 1,
        col: 10,
        why: "the callee is an int",
    },
    Case {
        src: "fn f(a: int): int { return a; }\nlet a = f();",
        code: Code::ArgumentCountMismatch,
        line: 2,
        col: 10,
        why: "the call passes too few arguments",
    },
    Case {
        src: "fn f(a: int): int { return a; }\nlet a = f(1, 2);",
        code: Code::ArgumentCountMismatch,
        line: 2,
        col: 10,
        why: "the call passes too many arguments",
    },
    Case {
        src: "fn f(a: int): int { return a; }\nlet a = f(true);",
        code: Code::ArgumentTypeMismatch,
        line: 2,
        col: 11,
        why: "the argument is a bool where the parameter is an int",
    },
    Case {
        src: "fn f(): int { return true; }",
        code: Code::ReturnTypeMismatch,
        line: 1,
        col: 15,
        why: "the returned value is a bool where the return type is int",
    },
    Case {
        src: "fn f(): int { true; }",
        code: Code::ReturnTypeMismatch,
        line: 1,
        col: 13,
        why: "the body falls through with a bool where the return type is int",
    },
    Case {
        src: "let a: int = true;",
        code: Code::AnnotationMismatch,
        line: 1,
        col: 1,
        why: "the annotation says int and the initializer is a bool",
    },
    Case {
        src: "let a = if true { 1 } else { true };",
        code: Code::BranchTypeMismatch,
        line: 1,
        col: 9,
        why: "the branches of the `if` have different types",
    },
    Case {
        src: "fn f(): int { return 1; }\nlet f = 2;",
        code: Code::DuplicateLet,
        line: 2,
        col: 1,
        why: "a `let` takes the name a function already declared",
    },
    Case {
        src: "fn f(): int { return 1; }\nfn f(): int { return 2; }",
        code: Code::DuplicateLet,
        line: 2,
        col: 1,
        why: "two functions share one name",
    },
    Case {
        src: "fn f(a: int, a: int): int { return a; }",
        code: Code::DuplicateLet,
        line: 1,
        col: 14,
        why: "one parameter is declared twice",
    },
    Case {
        src: "type P = { x: int, x: bool };",
        code: Code::DuplicateRecordField,
        line: 1,
        col: 20,
        why: "a record type names one field twice",
    },
];

const POSITIVE_CASES: &[&str] = &[
    "let a = 1;\nlet b = a + 2 * 3;\nlet c = !(b == 6);",
    "let a = if true { 1 } else { 2 };",
    "fn id(a: int): int { return a; }\nlet r = id(7);",
    "fn id(a: int): int { return a; }\nlet g = id;\nlet r = g(7);",
    "fn id(a: int): int { return a; }\nlet g: (int) => int = id;\nlet r = g(7);",
    "fn f(): int { let a = 1; if true { let a = 2; return a; } else { return a; } }",
    "fn pick(c: bool): int { if c { return 1; }; return 2; }",
    "fn note(c: bool): unit { if c { let a = 1; } }",
    "type Point = { x: int, y: int };\nfn area(p: Point): int { return p.x * p.y; }\nlet origin: Point = { x: 0, y: 0 };\nlet size = area({ x: 3, y: 4 });\n",
    "type Odd = { a: bool, b: int };\nlet o: Odd = { b: 1, a: true };\n",
    "fn outer(): int { fn inner(a: int): int { return a * 2; } return inner(21); }",
    "fn f(a: int): int { return a; }\nfn g(b: int): int { return f(b + 1); }\nlet r = g(1);",
];

fn workspace_file(relative: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

#[test]
fn every_negative_case_reports_the_code_and_position_its_rule_demands() {
    // Every broken row is collected, so one run shows the whole blast radius of
    // a wrong check instead of only the first row that noticed.
    let mut broken: Vec<String> = Vec::new();
    for case in NEGATIVE_CASES {
        let program = parse_source(case.src).expect("the case must parse");
        let diags = check_program(&program);
        let Some(first) = diags.first() else {
            broken.push(format!("{}: no diagnostic", case.why));
            continue;
        };
        if first.code != case.code {
            broken.push(format!(
                "{}: wanted {}, got {}",
                case.why, case.code, first.code
            ));
        }
        if (first.pos.line, first.pos.col) != (case.line, case.col) {
            broken.push(format!(
                "{}: wanted line {} column {}, got line {} column {}",
                case.why, case.line, case.col, first.pos.line, first.pos.col
            ));
        }
    }
    assert_eq!(
        broken,
        Vec::<String>::new(),
        "{} rows are wrong",
        broken.len()
    );
}

#[test]
fn the_table_covers_at_least_twenty_four_constructs() {
    assert!(
        NEGATIVE_CASES.len() >= 24,
        "the table has {} rows",
        NEGATIVE_CASES.len()
    );
}

#[test]
fn the_table_covers_every_code_the_checker_can_report() {
    const ALL_CODES: &[Code] = &[
        Code::UnknownName,
        Code::DuplicateLet,
        Code::UnknownTypeName,
        Code::ConditionNotBool,
        Code::NotOperandNotBool,
        Code::ArithmeticOperandNotInt,
        Code::ComparisonOperandNotInt,
        Code::EqualityOperandMismatch,
        Code::RecordFieldMismatch,
        Code::RecordExtraField,
        Code::RecordMissingField,
        Code::DuplicateRecordField,
        Code::FieldAccessNotRecord,
        Code::UnknownField,
        Code::CallNotFunction,
        Code::ArgumentCountMismatch,
        Code::ArgumentTypeMismatch,
        Code::ReturnTypeMismatch,
        Code::BranchTypeMismatch,
        Code::TransientAliased,
        Code::TransientConsumed,
        Code::TransientNotStorable,
    ];
    for code in ALL_CODES {
        assert!(
            NEGATIVE_CASES.iter().any(|case| case.code == *code),
            "{code} has no row in the table"
        );
    }
}

#[test]
fn the_sample_program_has_no_diagnostics() {
    let path = workspace_file("examples/hello.fl");
    let source = fs::read_to_string(&path).expect("read the sample program");
    let program = parse_source(&source).expect("the sample program parses");
    assert!(
        check_program(&program).is_empty(),
        "the sample program must check: {:?}",
        check_program(&program)
    );
}

#[test]
fn every_positive_case_has_no_diagnostics() {
    for src in POSITIVE_CASES {
        let program = parse_source(src).expect("the case must parse");
        assert!(
            check_program(&program).is_empty(),
            "the case must check: {src}: {:?}",
            check_program(&program)
        );
    }
}

#[test]
fn one_mistake_reports_one_diagnostic_and_not_a_cascade() {
    let program = parse_source("let a = nope + 1;").expect("parses");
    let diags = check_program(&program);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].code, Code::UnknownName);
}

#[test]
fn the_checker_collects_every_diagnostic_instead_of_stopping_at_the_first() {
    let program = parse_source("let a = nope;\nlet b = 1 + true;\nlet a = 2;").expect("parses");
    let diags = check_program(&program);
    let codes: Vec<Code> = diags.iter().map(|diag| diag.code).collect();
    assert_eq!(
        codes,
        vec![
            Code::UnknownName,
            Code::ArithmeticOperandNotInt,
            Code::DuplicateLet
        ]
    );
}

#[test]
fn a_return_inside_a_branch_is_checked_against_the_return_type() {
    let program = parse_source("fn f(c: bool): int { if c { return true; } else { return 2; } }")
        .expect("parses");
    let diags = check_program(&program);
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].code, Code::ReturnTypeMismatch);
}
