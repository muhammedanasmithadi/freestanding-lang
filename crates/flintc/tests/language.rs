//! Every claim in docs/LANGUAGE.md, checked by running code.
//!
//! The reference describes the language as the compiler implements it. This
//! test drives the same surface a user drives, so a claim that stops holding
//! fails here instead of silently aging in the document.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn driver() -> PathBuf {
    let candidate = workspace().join("target/debug/flintc");
    assert!(candidate.exists(), "the driver must be built first");
    candidate
}

fn workspace() -> PathBuf {
    let mut at = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    loop {
        let manifest = at.join("Cargo.toml");
        if let Ok(text) = fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                return at;
            }
        }
        let Some(parent) = at.parent() else {
            panic!("no workspace root above the test crate");
        };
        at = parent.to_path_buf();
    }
}

/// Build a source file inside the workspace, since the driver links the runtime
/// archive it finds beside the source.
fn source(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flint-lang-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create the temp dir");
    let path = dir.join(format!("{name}.fl"));
    fs::write(&path, body).expect("write the source");
    path
}

/// Run a file to completion and return its stdout and status.
fn run(name: &str, body: &str) -> (String, i32) {
    let path = source(name, body);
    let output = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .output()
        .expect("the driver runs");
    // A failure the driver reports about the file rather than about the run
    // lands on stderr, so both streams carry what a test asserts on.
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (text, output.status.code().unwrap_or(-1))
}

/// Check a file and return the diagnostics.
fn check(name: &str, body: &str) -> (String, i32) {
    let path = source(name, body);
    let output = Command::new(driver())
        .arg(&path)
        .arg("--check")
        .output()
        .expect("the driver runs");

    // A lexer or parser failure reports on stderr and a type failure reports on
    // stdout, so both streams carry diagnostics.
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (text, output.status.code().unwrap_or(-1))
}

const PRELUDE: &str = "\
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_bool(v: bool): unit {}
fn flint_rt_put_str(s: string): unit {}
fn flint_rt_str_len(s: string): int {}
fn flint_rt_str_at(s: string, i: int): int {}
fn nl(): unit { flint_rt_put_byte(10); }
fn say(s: string): unit { flint_rt_put_str(s); nl(); }
fn show(s: string, v: int): unit { flint_rt_put_str(s); flint_rt_put_str(\"=\"); flint_rt_put_i64(v); nl(); }
fn show_b(s: string, v: bool): unit { flint_rt_put_str(s); flint_rt_put_str(\"=\"); flint_rt_put_bool(v); nl(); }
";

#[test]
fn arithmetic_traps_instead_of_wrapping() {
    let (out, status) = run(
        "overflow",
        &format!("{PRELUDE}fn id(x: int): int {{ return x; }}\nlet big = id(9223372036854775807);\nlet sum = big + 1;\n"),
    );
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: integer overflow\n");
}

#[test]
fn hexadecimal_integers_have_decimal_values() {
    let source = format!(
        "{PRELUDE}\
let sixteen = 0x10;\n\
let lower = 0xff;\n\
let upper = 0xFF;\n\
let decimal_zero = 0;\n\
let hex_zero = 0x0;\n\
let largest = 0x7fffffffffffffff;\n\
let sum = 0x10 + 1;\n\
flint_rt_put_i64(sixteen);\n\
nl();\n\
flint_rt_put_i64(lower);\n\
nl();\n\
flint_rt_put_i64(upper);\n\
nl();\n\
flint_rt_put_i64(decimal_zero);\n\
nl();\n\
flint_rt_put_i64(hex_zero);\n\
nl();\n\
flint_rt_put_i64(largest);\n\
nl();\n\
flint_rt_put_i64(sum);\n\
nl();\n"
    );
    let (out, status) = run("hex-values", &source);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out,
        "16\n255\n255\n0\n0\n9223372036854775807\n17\n"
    );
}

#[test]
fn malformed_hexadecimal_integers_are_lexer_diagnostics() {
    for (name, body, detail) in [
        (
            "hex-bare",
            "let x = 0x;",
            "hexadecimal integer literal '0x' needs at least one hexadecimal digit",
        ),
        (
            "hex-invalid",
            "let x = 0xg;",
            "invalid hexadecimal digit 'g' in integer literal",
        ),
    ] {
        let (out, status) = check(name, body);
        assert_ne!(status, 0, "{out}");
        assert!(out.contains("line 1, column 9"), "{out}");
        assert!(out.contains(detail), "{out}");
    }
}

#[test]
fn a_hexadecimal_integer_that_does_not_fit_is_refused() {
    let (out, status) = check(
        "hex-overflow",
        "let x = 0x8000000000000000;",
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("integer literal '0x8000000000000000' does not fit in 64 bits"),
        "{out}"
    );
}

#[test]
fn division_by_zero_reports() {
    let (out, status) = run(
        "divzero",
        &format!("{PRELUDE}fn id(x: int): int {{ return x; }}\nlet seven = id(7);\nlet bad = seven / 0;\n"),
    );
    assert_eq!(status, 134);
    assert_eq!(out, "flint: division by zero\n");
}

#[test]
fn a_string_index_outside_the_string_traps() {
    let (out, status) = run(
        "index",
        &format!("{PRELUDE}let s = \"ab\";\nlet bad = flint_rt_str_at(s, 2);\n"),
    );
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: index out of range\n");
}

#[test]
fn a_condition_must_be_a_bool() {
    let (out, status) = check(
        "condition",
        &format!("{PRELUDE}let n = 1;\nlet x = if n {{ 1; }} else {{ 2; }};\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_CONDITION_NOT_BOOL"), "{out}");
}

#[test]
fn truthiness_has_no_symbol() {
    let (out, status) = check("andand", "let a = true;\nlet b = false;\nlet c = a && b;\n");
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("unexpected character '&'"), "{out}");
}

#[test]
fn arithmetic_requires_int_on_both_sides() {
    let (out, status) = check(
        "arith",
        &format!("{PRELUDE}let a = 1;\nlet b = true;\nlet c = a + b;\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_ARITHMETIC_OPERAND_NOT_INT"), "{out}");
}

#[test]
fn an_annotation_that_disagrees_named_the_code() {
    let (out, status) = check("annotation", &format!("{PRELUDE}let s: string = 1;\n"));
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_ANNOTATION_MISMATCH"), "{out}");
    assert!(
        out.contains("declares string but the initializer is int"),
        "{out}"
    );
}

#[test]
fn a_wrong_runtime_signature_names_both_sides() {
    let (out, status) = check(
        "runtime",
        &format!("{PRELUDE}fn flint_rt_str_len(s: string): string {{}}\nlet n = flint_rt_str_len(\"hi\");\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_RUNTIME_SIGNATURE_MISMATCH"), "{out}");
    assert!(out.contains("the runtime answers (string) => int"), "{out}");
}

#[test]
fn an_if_statement_needs_its_semicolon() {
    let (out, status) = check(
        "semicolon",
        "fn f(n: int): int { if n > 0 { return 1; } return 0; }\nlet x = f(1);\n",
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("expected ';'"), "{out}");
}

#[test]
fn the_canonical_print_reparses_to_itself() {
    // The printer emits canonical source, so printing a file and printing that
    // output must give the same bytes. An if statement that another statement
    // followed lost its mandatory semicolon, so the printer's own output failed
    // to parse. Caught on 2026-12-01 by examples/stress/print.fl, which is the
    // fixture here.
    let source = workspace().join("examples/stress/print.fl");
    let first = Command::new(driver())
        .arg(&source)
        .output()
        .expect("prints");
    assert!(first.status.success(), "the program must print");
    let printed = std::env::temp_dir().join("flint-lang-roundtrip.fl");
    fs::write(&printed, &first.stdout).expect("write the printed file");
    let second = Command::new(driver())
        .arg(&printed)
        .output()
        .expect("prints again");
    assert!(second.status.success(), "the printed file must parse again");
    assert_eq!(first.stdout, second.stdout, "two prints must agree");
}

#[test]
fn strings_compare_byte_for_byte() {
    let (out, status) = run(
        "streq",
        &format!("{PRELUDE}let a = \"Ana\";\nlet b = \"Ana\";\nlet c = \"Bob\";\nshow(\"eq\", if a == b {{ 1; }} else {{ 0; }});\nshow(\"differ\", if a == c {{ 1; }} else {{ 0; }});\n"),
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "eq=1\ndiffer=0\n");
}

#[test]
fn records_compare_field_by_field() {
    let (out, status) = run(
        "receq",
        &format!("{PRELUDE}type Card = {{ name: string, n: int }};\nlet one: Card = {{ name: \"Ana\", n: 1 }};\nlet two: Card = {{ name: \"Ana\", n: 1 }};\nshow(\"eq\", if one == two {{ 1; }} else {{ 0; }});\n"),
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "eq=1\n");
}

#[test]
fn string_escapes_are_the_ones_the_lexer_reads() {
    let (out, status) = run(
        "escapes",
        &format!("{PRELUDE}flint_rt_put_str(\"a\\tb\\nc\\\"d\\\\e\");\n"),
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "a\tb\nc\"d\\e");
}

#[test]
fn a_record_literal_names_every_field_once() {
    let (out, status) = check(
        "missing",
        &format!("{PRELUDE}type P = {{ x: int, y: int }};\nlet p: P = {{ x: 1 }};\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_RECORD_MISSING_FIELD"), "{out}");

    let (out, status) = check(
        "extra",
        &format!("{PRELUDE}type P = {{ x: int, y: int }};\nlet p: P = {{ x: 1, y: 2, z: 3 }};\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_RECORD_EXTRA_FIELD"), "{out}");
}

#[test]
fn a_function_may_call_one_declared_later() {
    let (out, status) = run(
        "forward",
        &format!("{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ show(\"later\", other(1)); }}\nfn other(x: int): int {{ return x + 41; }}\nmain();\n"),
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "later=42\n");
}

#[test]
fn a_function_may_read_a_top_level_binding_from_any_caller() {
    // A top-level binding lives in a slot of its own. When it lived in the
    // frame the program ran in, a function called from another function read
    // whatever memory sat at the offset the binding had used. A binding must be
    // declared before it is read, which is why the values come first.
    let (out, status) = run(
        "globals",
        &format!(
            "{PRELUDE}let EMPTY = 0;\nlet NOT_A_DIGIT = 1;\nlet OVERFLOW = 2;\nfn pick(i: int): int {{\n  if i == 0 {{ return EMPTY; }};\n  if i == 1 {{ return NOT_A_DIGIT; }};\n  return OVERFLOW;\n}}\nfn main(): unit {{ show(\"zero\", pick(0)); show(\"one\", pick(1)); show(\"two\", pick(2)); }}\nmain();\n"
        ),
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "zero=0\none=1\ntwo=2\n");
}

#[test]
fn a_loop_runs_past_the_depth_recursion_stops_at() {
    // The loop holds one cursor in one frame, so its count is not bounded by
    // the stack the way a recursion is. Five million passes where 680 frames
    // of recursion trap.
    let src = format!(
        "{PRELUDE}\nfn chk(i: int): int {{ let s = \"a\"; if flint_rt_str_len(s) > 0 {{ return flint_rt_str_at(s, 0); }} else {{ return -1; }} }}\nfn main(): unit {{\n  let acc = 0;\n  for i in 0..5000000 {{\n    let c = chk(i);\n    if i == 4999999 {{ show(\"last\", c); }}\n  }};\n  show(\"done\", 0);\n}}\nmain();\n"
    );
    let (out, status) = run("loop", &src);
    assert_eq!(status, 0, "{out}");
    assert!(out.contains("last=97"), "{out}");
    assert!(out.contains("done"), "{out}");
}

#[test]
fn a_loop_bound_that_is_not_an_int_is_refused() {
    let src = format!("{PRELUDE}let s = \"x\";\nfor i in 0..s {{ let a = 1; }}\n");
    let (out, status) = check("loopbound", &src);
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("upper bound of a loop must be an int"),
        "{out}"
    );
}

#[test]
fn a_recursion_that_never_bottoms_out_reports_the_stack() {
    let (out, status) = run(
        "deep",
        &format!("{PRELUDE}fn down(n: int): int {{ if n == 0 {{ return 0; }} else {{ return down(n + 1); }} }}\ndown(1);\n"),
    );
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: the stack is exhausted\n");
}

#[test]
fn a_block_holds_one_value_per_slot_and_reads_by_index() {
    // A block is a pair in the arena: the values first, then the count. Both
    // travel together, so a reader checks a bound and a comparison compares.
    let src = format!(
        "{PRELUDE}\nfn main(): unit {{\n  let xs: [int] = [10, 20, 30];\n  show(\"first\", xs[0]);\n  show(\"last\", xs[2]);\n  let ys: [int] = [10, 20, 30];\n  show_b(\"equal\", xs == ys);\n  let zs: [int] = [10, 20, 31];\n  show_b(\"differs\", xs == zs);\n}}\nmain();\n"
    );
    let (out, status) = run("block", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["first=10", "last=30", "equal=1", "differs=0"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_block_of_a_compound_value_compares_all_the_way_down() {
    // Every element is one word, so a block of records holds pointers. The
    // comparison follows them rather than comparing addresses.
    let src = format!(
        "{PRELUDE}\ntype P = {{ x: int, y: int }};\nfn main(): unit {{\n  let pts: [P] = [{{ x: 1, y: 2 }}, {{ x: 3, y: 4 }}];\n  let same: [P] = [{{ x: 1, y: 2 }}, {{ x: 3, y: 4 }}];\n  show_b(\"equal\", pts == same);\n  let other: [P] = [{{ x: 1, y: 2 }}, {{ x: 9, y: 4 }}];\n  show_b(\"differs\", pts == other);\n  show(\"second_x\", pts[1].x);\n}}\nmain();\n"
    );
    let (out, status) = run("blockrec", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["equal=1", "differs=0", "second_x=3"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_read_past_the_end_of_a_block_stops_the_program() {
    // The length travels with the block, so the read checks it. A program that
    // walks too far reports the index rather than reading the arena.
    let src = format!(
        "{PRELUDE}\nfn main(): unit {{\n  let xs: [int] = [1, 2, 3];\n  let i = 3;\n  let v: int = xs[i];\n  flint_rt_put_i64(v);\n}}\nmain();\n"
    );
    let (out, status) = run("blockoob", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: index out of range\n");
}

#[test]
fn a_block_of_mixed_element_types_is_refused() {
    // One block holds one type, so a second kind is refused at the literal
    // rather than being coerced into the first.
    let (out, status) = check(
        "mixed",
        &format!("{PRELUDE}let xs: [int] = [1, \"two\"];\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("one block holds one type, found int and string"),
        "{out}"
    );
}

#[test]
fn an_index_on_a_value_that_is_not_a_block_is_refused() {
    let (out, status) = check(
        "indexrec",
        &format!("{PRELUDE}let r = {{ a: 1 }};\nlet v = r[0];\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("an index reads a block, and { a: int } is not one"),
        "{out}"
    );
}

#[test]
fn a_string_builds_from_parts_and_reads_by_position() {
    // The primitives a program reaches for when it parses text: a slice, a
    // trim, a fold, and three questions about the bytes. Each answers with a
    // fresh pair in the arena, so a program that builds a string from parts
    // frees each part by dropping the arena.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_str_starts_with(s: string, p: string): bool {{}}\n\
fn flint_rt_str_index_of(s: string, n: string): int {{}}\n\
fn flint_rt_str_includes(s: string, n: string): bool {{}}\n\
fn flint_rt_str_trim(s: string): string {{}}\n\
fn flint_rt_str_to_lower(s: string): string {{}}\n\
fn flint_rt_str_slice(s: string, a: int, b: int): string {{}}\n\
fn main(): unit {{\n\
  let padded = \"  Hello, World  \";\n\
  show(\"len\", flint_rt_str_len(flint_rt_str_trim(padded)));\n\
  say(flint_rt_str_trim(padded));\n\
  say(flint_rt_str_to_lower(padded));\n\
  say(flint_rt_str_slice(padded, 2, 7));\n\
  show_b(\"starts\", flint_rt_str_starts_with(\"--format\", \"--\"));\n\
  show_b(\"has\", flint_rt_str_includes(\"--format\", \"form\"));\n\
  show(\"at\", flint_rt_str_index_of(\"1-3,4-6\", \",\"));\n\
}}\nmain();\n"
    );
    let (out, status) = run("strprim", &src);
    assert_eq!(status, 0, "{out}");
    for line in [
        "len=12",
        "Hello, World",
        "  hello, world  ",
        "Hello",
        "starts=1",
        "has=1",
        "at=3",
    ] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_string_splits_and_its_pieces_join_again() {
    // Two operations that walk a block of strings, which is what a program
    // does to a comma-separated list: split it, look at one piece, and put it
    // back together with something between the pieces.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_str_split(s: string, sep: string): [string] {{}}\n\
fn flint_rt_str_join(parts: [string], sep: string): string {{}}\n\
fn flint_rt_str_trim(s: string): string {{}}\n\
fn main(): unit {{\n\
  let parts = flint_rt_str_split(\"a, b ,c\", \",\");\n\
  say(parts[0]);\n\
  say(parts[1]);\n\
  say(parts[2]);\n\
  say(flint_rt_str_join(parts, \"|\"));\n\
  say(flint_rt_str_join(parts, \"\"));\n\
}}\nmain();\n"
    );
    let (out, status) = run("strsplit", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["a", " b ", "c", "a| b |c", "a b c"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_record_spread_builds_a_new_value_and_leaves_the_base_alone() {
    // A record literal names the record its unnamed fields come from. The
    // spread is the one construct that produces a record without writing every
    // field down, and it produces a *new* block, so the base is untouched.
    let src = format!(
        "{PRELUDE}\
type Opts = {{ out: string, format: int, margin: string }};\n\
fn main(): unit {{\n\
  let base: Opts = {{ out: \"a.pdf\", format: 1, margin: \"10mm\" }};\n\
  let wider: Opts = {{ ..base, out: \"b.pdf\" }};\n\
  say(wider.out);\n\
  show(\"format\", wider.format);\n\
  say(wider.margin);\n\
  let both: Opts = {{ ..base, out: \"c.pdf\", margin: \"20mm\" }};\n\
  say(both.out);\n\
  say(both.margin);\n\
  say(base.out);\n\
  say(base.margin);\n\
}}\nmain();\n"
    );
    let (out, status) = run("spread", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["b.pdf", "format=1", "10mm", "c.pdf", "20mm", "a.pdf"] {
        assert!(out.contains(line), "{out}");
    }
    // The base is untouched, so its last two reads are its own values.
    let tail: Vec<&str> = out.lines().rev().take(2).collect();
    assert_eq!(tail, vec!["10mm", "a.pdf"], "{out}");
}

#[test]
fn a_record_spread_with_no_annotation_follows_the_bases_order() {
    // With nothing to follow, the merged layout keeps the base's field order and
    // appends the literal's own, which is the order the checker infers and the
    // reader then walks.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\n\
  let base = {{ a: 1, b: \"two\", c: 3 }};\n\
  let wider = {{ ..base, b: \"TWO\", d: 4 }};\n\
  show(\"a\", wider.a);\n\
  say(wider.b);\n\
  show(\"c\", wider.c);\n\
  show(\"d\", wider.d);\n\
}}\nmain();\n"
    );
    let (out, status) = run("spreadinf", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["a=1", "TWO", "c=3", "d=4"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_record_literal_spreading_something_that_is_not_a_record_is_refused() {
    let (out, status) = check(
        "spreadbad",
        &format!("{PRELUDE}let xs = [1, 2];\nlet r = {{ ..xs, a: 1 }};\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("a record literal spreads a record, and [int] is not one"),
        "{out}"
    );
}

#[test]
fn a_spread_keeps_the_bases_field_order_so_a_reader_agrees() {
    // The third occurrence of the same class of bug, and the reason this test
    // exists: every new construct introduces a layout, and a layout the writer
    // builds one way and the reader walks another is a silent wrong value. A
    // spread keeps the base's field order, so a field the literal names changes
    // its value and not its position.
    let src = format!(
        "{PRELUDE}\
type Four = {{ a: int, b: int, c: int, d: int }};\n\
fn shift(base: Four): Four {{ return {{ ..base, c: 99 }}; }}\n\
fn main(): unit {{\n\
  let start: Four = {{ a: 1, b: 2, c: 3, d: 4 }};\n\
  let moved = shift(start);\n\
  show(\"a\", moved.a);\n\
  show(\"b\", moved.b);\n\
  show(\"c\", moved.c);\n\
  show(\"d\", moved.d);\n\
  show(\"start_c\", start.c);\n\
}}\nmain();\n"
    );
    let (out, status) = run("spreadorder", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["a=1", "b=2", "c=99", "d=4", "start_c=3"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_block_reports_its_own_length_to_a_program_that_walks_it() {
    // A walk over a block of anything needs to know when to stop, and the
    // count travels with the block, so the read is one load.
    let src = format!(
        "{PRELUDE}\
type Row = {{ v: int }};\n\
fn flint_rt_block_len(b: [never]): int {{}}\n\
fn walk(rows: [Row], index: int, total: int): int {{\n\
  if index >= total {{ return 0; }};\n\
  return rows[index].v + walk(rows, index + 1, total);\n\
}}\n\
fn main(): unit {{\n\
  let rows: [Row] = [{{ v: 10 }}, {{ v: 20 }}, {{ v: 30 }}];\n\
  let total: int = flint_rt_block_len(rows);\n\
  show(\"count\", total);\n\
  show(\"sum\", walk(rows, 0, total));\n\
}}\nmain();\n"
    );
    let (out, status) = run("blocklen", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["count=3", "sum=60"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_keyed_block_holds_an_entry_per_key_and_replaces_rather_than_grows() {
    // A keyed block is a block whose entries are records with a string key in
    // their first field. The insert answers with a new block: one whose key the
    // block holds is replaced in place, so the length and the order stay, and
    // one whose key is new is appended. The block it came from is untouched.
    let src = format!(
        "{PRELUDE}\
type Entry = {{ key: string, value: int }};\n\
fn flint_rt_keyed_index(entries: [never], key: string): int {{}}\n\
fn flint_rt_keyed_put(entries: [never], entry: never): [never] {{}}\n\
fn flint_rt_block_len(b: [never]): int {{}}\n\
fn flint_rt_int_to_text(v: int): string {{}}\n\
fn value_of(entries: [Entry], key: string): int {{\n\
  let at = flint_rt_keyed_index(entries, key);\n\
  if at < 0 {{ return 0 - 1; }};\n\
  return entries[at].value;\n\
}}\n\
fn main(): unit {{\n\
  let empty: [Entry] = [];\n\
  let one = flint_rt_keyed_put(empty, {{ key: \"out\", value: 1 }});\n\
  let two = flint_rt_keyed_put(one, {{ key: \"format\", value: 4 }});\n\
  let three = flint_rt_keyed_put(two, {{ key: \"margin\", value: 9 }});\n\
  show(\"len\", flint_rt_block_len(three));\n\
  show(\"out\", value_of(three, \"out\"));\n\
  show(\"format\", value_of(three, \"format\"));\n\
  show(\"absent\", value_of(three, \"nope\"));\n\
  let four = flint_rt_keyed_put(three, {{ key: \"format\", value: 7 }});\n\
  show(\"len_after\", flint_rt_block_len(four));\n\
  show(\"replaced\", value_of(four, \"format\"));\n\
  show(\"original\", value_of(three, \"format\"));\n\
  say(\"count=\" + flint_rt_int_to_text(flint_rt_block_len(four)));\n\
  say(flint_rt_int_to_text(0 - 4200));\n\
}}\nmain();\n"
    );
    let (out, status) = run("keyed", &src);
    assert_eq!(status, 0, "{out}");
    for line in [
        "len=3",
        "out=1",
        "format=4",
        "absent=-1",
        "len_after=3",
        "replaced=7",
        "original=4",
    ] {
        assert!(out.contains(line), "{out}");
    }
    assert!(out.contains("count=3"), "{out}");
    assert!(out.contains("-4200"), "{out}");
}

#[test]
fn a_file_uses_a_library_file_beside_it_and_calls_its_declarations() {
    // A file names another file, and the used file's statements are laid out
    // before this file's own, so its declarations are in scope.
    let dir = tempdir("used");
    std::fs::write(
        dir.join("prelude.fl"),
        "fn nl(): unit { flint_rt_put_byte(10); }\nfn say(s: string): unit { flint_rt_put_str(s); nl(); }\n",
    )
    .expect("the library writes");
    let src = "use \"prelude.fl\";\nfn main(): unit { say(\"from a library\"); }\nmain();\n";
    let (out, status) = run_in(&dir, "used", src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "from a library\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_use_of_a_file_that_is_not_there_reports_the_file_it_could_not_read() {
    let dir = tempdir("missing");
    let src = "use \"nope.fl\";\nfn main(): unit {}\nmain();\n";
    let (out, status) = run_in(&dir, "missing", src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("cannot read nope.fl"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_cycle_of_files_reports_the_chain_rather_than_never_ending() {
    let dir = tempdir("cycle");
    std::fs::write(
        dir.join("a.fl"),
        "use \"b.fl\";\nfn main(): unit {}\nmain();\n",
    )
    .expect("a writes");
    std::fs::write(dir.join("b.fl"), "use \"a.fl\";\nfn main(): unit {}\n").expect("b writes");
    let src = "use \"a.fl\";\nfn main(): unit {}\nmain();\n";
    let (out, status) = run_in(&dir, "cycle", src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("is a cycle"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn two_libraries_sharing_a_file_both_see_it() {
    // The diamond. The expansion tells a file it is walking now (`open`) from a
    // file it has already read (`laid`), so a shared file is laid out once and
    // both paths reach it. Refusing this was what stopped a shared file from
    // importing another shared file, and a program that imports the prelude plus
    // any module that also imports it.
    let dir = tempdir("diamond");
    std::fs::write(dir.join("d.fl"), "fn shared(): int { return 1; }\n").expect("d writes");
    std::fs::write(
        dir.join("b.fl"),
        "use \"d.fl\";\nfn b(): int { return shared() + 1; }\n",
    )
    .expect("b writes");
    std::fs::write(
        dir.join("c.fl"),
        "use \"d.fl\";\nfn c(): int { return shared() + 2; }\n",
    )
    .expect("c writes");
    let src =
        "use \"b.fl\";\nuse \"c.fl\";\nfn main(): unit { flint_rt_put_i64(b() + c()); }\nmain();\n";
    let (out, status) = run_in(&dir, "diamond", src);
    assert_eq!(status, 0, "{out}");
    // b reaches shared and adds one, c reaches shared and adds two.
    assert_eq!(out.trim(), "5", "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_cycle_through_a_shared_file_is_still_refused() {
    // A diamond and a cycle must not collapse into each other. The shared file
    // uses one of the libraries that uses it, so the chain closes while it is
    // being walked, and `open` is what catches it rather than `laid`.
    let dir = tempdir("diamondcycle");
    std::fs::write(
        dir.join("d.fl"),
        "use \"b.fl\";\nfn shared(): int { return 1; }\n",
    )
    .expect("d writes");
    std::fs::write(
        dir.join("b.fl"),
        "use \"d.fl\";\nfn b(): int { return shared() + 1; }\n",
    )
    .expect("b writes");
    std::fs::write(
        dir.join("c.fl"),
        "use \"d.fl\";\nfn c(): int { return shared() + 2; }\n",
    )
    .expect("c writes");
    let src =
        "use \"b.fl\";\nuse \"c.fl\";\nfn main(): unit { flint_rt_put_i64(b() + c()); }\nmain();\n";
    let (out, status) = run_in(&dir, "diamondcycle", src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("is a cycle"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_comment_after_a_multi_byte_character_does_not_panic_the_lexer() {
    // `Pos::offset` is a byte offset and the cursor's index counts characters,
    // and the comment handler sliced the source with one of each. The two agree
    // until a program carries a character longer than one byte, and a comment
    // after one panicked with a reversed byte range instead of lexing.
    let (out, status) = run(
        "multibyte_comment",
        "fn flint_rt_put_byte(b: int): unit {}\nfn flint_rt_put_str(s: string): unit {}\nfn f(): string { return \"…\"; }\n// a comment below a three-byte character\nfn main(): unit { flint_rt_put_str(f()); flint_rt_put_byte(10); }\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
}

#[test]
fn a_loop_counter_shadows_a_binding_of_the_same_name() {
    // The counter is bound in the scope the loop pushes, and the binding before
    // the loop lives in an inner one, so the body reads the counter. The
    // emitter bound it in the outermost scope instead, which loses every lookup
    // to the `let`: `let i = 5; for i in 0..3 { print(i) }` printed 5,5,5 and
    // the loop's own counter was a word nothing could name. A loop that reads
    // its own counter as the value it was given before it is a program that
    // answers with a number nothing computed.
    let (out, status) = run(
        "loop_shadow",
        "fn main(): unit {\n  let i = 5;\n  for i in 0..3 { flint_rt_put_i64(i); flint_rt_put_byte(44); };\n  flint_rt_put_byte(10);\n}\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
    assert_eq!(out.trim(), "0,1,2,", "{out}");
}

#[test]
fn a_loop_counter_leaves_the_binding_it_shadowed_alone() {
    // The other half: the loop writes its own counter and the outer binding
    // holds what it held before, because the two are different words and the
    // counter is read-only inside the body.
    let (out, status) = run(
        "loop_shadow_after",
        "fn main(): unit {\n  let i = 9;\n  for i in 0..3 { flint_rt_put_i64(i); flint_rt_put_byte(44); };\n  flint_rt_put_byte(10);\n  flint_rt_put_i64(i);\n  flint_rt_put_byte(10);\n}\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines, vec!["0,1,2,", "9"], "{out}");
}

#[test]
fn a_while_loop_returns_on_first_pass() {
    // A while loop runs its body when the condition holds, and a return inside
    // the body leaves the function. The condition is re-read each pass, but a
    // return ends the loop immediately.
    let (out, status) = run(
        "while_return",
        "fn f(n: int): int {\n  while (n > 0) {\n    return n;\n  }\n  return 0;\n}\nfn main(): unit {\n  flint_rt_put_i64(f(10));\n  flint_rt_put_byte(10);\n  flint_rt_put_i64(f(0));\n  flint_rt_put_byte(10);\n}\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines, vec!["10", "0"], "{out}");
}

#[test]
fn a_while_loop_skips_body_when_condition_fails() {
    // The condition is read before the first pass. If it does not hold, the
    // body never runs and execution falls through.
    let (out, status) = run(
        "while_skip",
        "fn f(n: int): int {\n  while (n > 5) {\n    return n;\n  }\n  return 0;\n}\nfn main(): unit {\n  flint_rt_put_i64(f(3));\n  flint_rt_put_byte(10);\n  flint_rt_put_i64(f(7));\n  flint_rt_put_byte(10);\n}\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines, vec!["0", "7"], "{out}");
}

#[test]
fn a_while_loop_reads_condition_each_pass() {
    // A while loop re-reads its condition every pass. With an immutable value,
    // the condition never changes, so a loop that does not return or trap runs
    // forever. This test uses return to exit on the first pass when the
    // condition holds, and fall through when it does not.
    let (out, status) = run(
        "while_cond",
        "fn g(n: int): int {\n  while (n == 0) {\n    return 1;\n  }\n  return 0;\n}\nfn main(): unit {\n  flint_rt_put_i64(g(0));\n  flint_rt_put_byte(10);\n  flint_rt_put_i64(g(5));\n  flint_rt_put_byte(10);\n}\nmain();\n",
    );
    assert_eq!(status, 0, "{out}");
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines, vec!["1", "0"], "{out}");
}


#[test]
fn a_use_inside_a_block_is_refused_rather_than_inert() {
    // The expansion reads the top level only, so a `use` inside a block used to
    // survive into the checked tree as a statement the checker ignored: the
    // program ran with no error and without the names it asked for. It is
    // refused now, in a function body, in a branch, and in a loop body.
    let dir = tempdir("nesteduse");
    std::fs::write(dir.join("lib.fl"), "fn seven(): int { return 7; }\n").expect("lib writes");
    for (name, body) in [
        ("body", "fn main(): unit { use \"lib.fl\"; flint_rt_put_i64(seven()); }\nmain();\n"),
        (
            "branch",
            "fn main(): unit { if (1 == 1) { use \"lib.fl\"; flint_rt_put_i64(seven()); }; }\nmain();\n",
        ),
        (
            "loop",
            "fn main(): unit { for i in 0..2 { use \"lib.fl\"; flint_rt_put_i64(seven()); }; }\nmain();\n",
        ),
    ] {
        let (out, status) = run_in(&dir, name, body);
        assert_ne!(status, 0, "{name}: {out}");
        assert!(
            out.contains("E_USE_NOT_AT_TOP_LEVEL"),
            "{name} is not refused with its own code: {out}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_use_at_the_top_level_still_expands() {
    // The refusal must not reach the top level, where a `use` is the whole point
    // and the expansion has already replaced it before the checker runs.
    let dir = tempdir("topleveluse");
    std::fs::write(
        dir.join("lib.fl"),
        "fn nl(): unit { flint_rt_put_byte(10); }\nfn seven(): int { return 7; }\n",
    )
    .expect("lib writes");
    let src = "use \"lib.fl\";\nfn main(): unit { flint_rt_put_i64(seven()); nl(); }\nmain();\n";
    let (out, status) = run_in(&dir, "top", src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out.trim(), "7", "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_use_failure_names_the_file_that_wrote_the_use() {
    // A cycle through a library closes in the library, and a diagnostic that
    // names the file the driver was given sends a reader to a line that holds
    // neither the `use` nor the reason. This reported `root.fl: 5:1:` for a
    // `use` written on line 3 of the library, which is a different file.
    let dir = tempdir("usefile");
    std::fs::write(
        dir.join("root.fl"),
        "let pad = 1;\nlet pad2 = 2;\nlet pad3 = 3;\nlet pad4 = 4;\nuse \"lib.fl\";\nfn main(): unit {}\nmain();\n",
    )
    .expect("root writes");
    std::fs::write(
        dir.join("lib.fl"),
        "let one = 1;\nlet two = 2;\nuse \"root.fl\";\nfn x(): int { return 1; }\n",
    )
    .expect("lib writes");
    let (out, status) = run_in(
        &dir,
        "root",
        &fs::read_to_string(dir.join("root.fl")).expect("read"),
    );
    assert_ne!(status, 0, "{out}");
    // The line is the library's, and the file is the library's.
    assert!(out.contains("lib.fl:3,1"), "{out}");
    assert!(!out.contains("root.fl:5"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_use_that_cannot_be_read_names_the_file_that_wrote_it() {
    // The unreadable file is named by the `use` that named it, and the position
    // is where that `use` is written, which is in the used file and not in the
    // root.
    let dir = tempdir("usemissing");
    std::fs::write(
        dir.join("lib.fl"),
        "use \"gone.fl\";\nfn x(): int { return 1; }\n",
    )
    .expect("lib writes");
    let (out, status) = run_in(
        &dir,
        "root",
        "use \"lib.fl\";\nfn main(): unit {}\nmain();\n",
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("lib.fl:1,1"), "{out}");
    assert!(out.contains("cannot read gone.fl"), "{out}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_canonical_print_keeps_the_use_it_started_from() {
    // The printer shows the file as written, so a round trip through it
    // reproduces the use rather than the statements it expanded into.
    let dir = tempdir("printuse");
    std::fs::write(
        dir.join("prelude.fl"),
        "fn nl(): unit { flint_rt_put_byte(10); }\n",
    )
    .expect("the library writes");
    let src = "use \"prelude.fl\";\nfn main(): unit {}\nmain();\n";
    let path = dir.join("printuse.fl");
    std::fs::write(&path, src).expect("the program writes");
    let output = Command::new(driver())
        .arg(&path)
        .arg("--print")
        .output()
        .expect("the driver runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(printed.contains("use \"prelude.fl\";"), "{printed}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A directory inside the workspace, since the driver finds the runtime
/// archive beside the source and not beside the test.
fn tempdir(name: &str) -> PathBuf {
    let mut at = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    loop {
        let manifest = at.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                break;
            }
        }
        let Some(parent) = at.parent() else {
            panic!("no workspace root above the test");
        };
        at = parent.to_path_buf();
    }
    let dir = at.join("target").join("flint-tests").join(name);
    std::fs::create_dir_all(&dir).expect("create the test dir");
    dir
}

/// Write a file and run it from its own directory, the shape a `use` needs.
fn run_in(dir: &Path, name: &str, body: &str) -> (String, i32) {
    let path = dir.join(format!("{name}.fl"));
    std::fs::write(&path, body).expect("write the source");
    let output = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .output()
        .expect("the driver runs");
    // A failure the driver reports about the file rather than about the run
    // lands on stderr, so both streams carry what a test asserts on.
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (text, output.status.code().unwrap_or(-1))
}

#[test]
fn the_assertion_suite_holds_every_invariant_it_states() {
    // The language's corners, asserted rather than printed, so a failure names
    // the invariant instead of a line of output to read.
    // The suite runs from where it lives, because it uses a library file beside
    // its own directory and a copy beside the test could not name it.
    let path = workspace().join("examples/stress/assert_suite.fl");
    let output = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .output()
        .expect("the driver runs");
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    let status = output.status.code().unwrap_or(-1);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "every assertion held\n");
}

#[test]
fn an_assertion_that_does_not_hold_names_what_it_expected() {
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ assert 1 + 1 == 3, \"one plus one is two\"; }}\nmain();\n"
    );
    let (out, status) = run("assertbad", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: assertion failed: one plus one is two\n");
}

#[test]
fn an_assertion_whose_condition_is_not_a_bool_is_refused() {
    let (out, status) = check(
        "assertcond",
        &format!(
            "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ assert 1, \"not a bool\"; }}\nmain();\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("the condition of an assert"), "{out}");
}

#[test]
fn an_assertion_whose_message_is_not_a_string_is_refused() {
    let (out, status) = check(
        "assertmsg",
        &format!(
            "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ assert 1 == 1, 42; }}\nmain();\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("the message of an assert must be a string, found int"),
        "{out}"
    );
}

#[test]
fn a_wrapping_product_keeps_the_low_word_where_the_language_would_trap() {
    // The language traps on overflow, so a program that wants the wrapping kind
    // asks for it by name.
    let src = format!(
        "{PRELUDE}fn flint_rt_wrap_mul(a: int, b: int): int {{}}\nfn main(): unit {{\n\
  show(\"small\", flint_rt_wrap_mul(31, 1));\n\
  show(\"big\", flint_rt_wrap_mul(31, 1000000));\n\
  show(\"wrap\", flint_rt_wrap_mul(31, 1000000000));\n\
}}\nmain();\n"
    );
    let (out, status) = run("wrapmul", &src);
    assert_eq!(status, 0, "{out}");
    // The low word is sixty-four bits, because that is the width `int` names.
    // The value used to read 935228928, the low thirty-two bits of the same
    // product, and the implementation had an extra narrowing through u32 to match.
    for line in ["small=31", "big=31000000", "wrap=31000000000"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_number_spells_itself_in_any_base_from_two_to_thirty_six() {
    let src = format!(
        "{PRELUDE}fn flint_rt_int_to_base(v: int, base: int): string {{}}\nfn main(): unit {{\n\
  say(flint_rt_int_to_base(255, 16));\n\
  say(flint_rt_int_to_base(255, 2));\n\
  say(flint_rt_int_to_base(35, 36));\n\
  say(flint_rt_int_to_base(0 - 255, 16));\n\
}}\nmain();\n"
    );
    let (out, status) = run("tobase", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["ff", "11111111", "z", "-ff"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_block_grows_by_one_append_and_leaves_the_original_alone() {
    // A block literal has the length it was written with, so a program that
    // builds one piece by piece asks for the append, and the answer is a new
    // block.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_append(b: [never], v: never): [never] {{}}\n\
fn flint_rt_block_len(b: [never]): int {{}}\n\
fn main(): unit {{\n\
  let start: [int] = [1, 2];\n\
  let grown: [int] = flint_rt_block_append(start, 3);\n\
  show(\"start\", flint_rt_block_len(start));\n\
  show(\"grown\", flint_rt_block_len(grown));\n\
  show(\"third\", grown[2]);\n\
  show(\"first_unchanged\", start[0]);\n\
}}\nmain();\n"
    );
    let (out, status) = run("append", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["start=2", "grown=3", "third=3", "first_unchanged=1"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_byte_becomes_the_one_byte_string_it_names() {
    // A word is rebuilt from bytes, so a byte has to be able to become a string
    // again.
    let src = format!(
        "{PRELUDE}fn flint_rt_char_text(b: int): string {{}}\nfn main(): unit {{\n\
  say(flint_rt_char_text(104) + flint_rt_char_text(105));\n\
  show(\"len\", flint_rt_str_len(flint_rt_char_text(65)));\n\
  show(\"value\", flint_rt_str_at(flint_rt_char_text(65), 0));\n\
}}\nmain();\n"
    );
    let (out, status) = run("chartext", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["hi", "len=1", "value=65"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_float_holds_a_finite_value_and_spells_it_back() {
    let src = format!(
        "{PRELUDE}\
fn flint_rt_text_of_f(v: float): string {{}}\n\
fn flint_rt_f_of_text(s: string): float {{}}\n\
fn flint_rt_f_of_int(v: int): float {{}}\n\
fn flint_rt_int_of_f(v: float): int {{}}\n\
fn show_f(label: string, v: float): unit {{ flint_rt_put_str(label); flint_rt_put_str(\"=\"); flint_rt_put_str(flint_rt_text_of_f(v)); nl(); }}\n\
fn main(): unit {{\n\
  let price = 1299.50;\n\
  show_f(\"price\", price);\n\
  show_f(\"gap\", price - 1200.0);\n\
  show_f(\"half\", price / 2.0);\n\
  show_f(\"text\", flint_rt_f_of_text(\"19.99\"));\n\
  show_f(\"of_int\", flint_rt_f_of_int(42));\n\
  show(\"int_of\", flint_rt_int_of_f(price));\n\
  show(\"cheaper\", if price < 1300.0 {{ 1; }} else {{ 0; }});\n\
}}\nmain();\n"
    );
    let (out, status) = run("float", &src);
    assert_eq!(status, 0, "{out}");
    for line in [
        "price=1299.500000",
        "gap=99.500000",
        "half=649.750000",
        "text=19.990000",
        "of_int=42.000000",
        "int_of=1299",
        "cheaper=1",
    ] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_float_comparison_folds_the_equal_case_in() {
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\n\
  show_b(\"le_eq\", 1.5 <= 1.5);\n\
  show_b(\"ge_eq\", 1.5 >= 1.5);\n\
  show_b(\"le_two\", 2.0 <= 2.0);\n\
  show_b(\"ge_two\", 2.0 >= 2.0);\n\
  show_b(\"le_neg\", -1.5 <= -1.5);\n\
  show_b(\"ge_neg\", -1.5 >= -1.5);\n\
  show_b(\"le_zero\", 0.0 <= 0.0);\n\
  show_b(\"ge_zero\", 0.0 >= 0.0);\n\
  show_b(\"le_less\", 1.0 <= 2.0);\n\
  show_b(\"le_more\", 2.0 <= 1.0);\n\
  show_b(\"ge_less\", 1.0 >= 2.0);\n\
  show_b(\"ge_more\", 2.0 >= 1.0);\n\
  show_b(\"lt_eq\", 1.5 < 1.5);\n\
  show_b(\"gt_eq\", 1.5 > 1.5);\n\
  show_b(\"eq_eq\", 1.5 == 1.5);\n\
  show_b(\"ne_eq\", 1.5 != 1.5);\n\
}}\nmain();\n"
    );
    let (out, status) = run("floatcmp", &src);
    assert_eq!(status, 0, "{out}");
    for line in [
        "le_eq=1",
        "ge_eq=1",
        "le_two=1",
        "ge_two=1",
        "le_neg=1",
        "ge_neg=1",
        "le_zero=1",
        "ge_zero=1",
        "le_less=1",
        "le_more=0",
        "ge_less=0",
        "ge_more=1",
        "lt_eq=0",
        "gt_eq=0",
        "eq_eq=1",
        "ne_eq=0",
    ] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_register_is_the_same_register_as_itself() {
    // Two names for one register are two names for one device, so they are the
    // same type. An `==` is still refused, but the type is not: a spurious
    // mismatch here refused an accumulator of registers with a message that
    // named the same type twice.
    // The register's three symbols need no declaration, and a declaration of
    // one is refused, which is the rule under test's neighbour: the type these
    // two names hold is the compiler's to compute and not a program's to spell.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\
  let a: volatile = flint_rt_volatile_u64(67108864);\
  let b: volatile = flint_rt_volatile_u64(67108864);\
  flint_rt_volatile_write(a, 1);\
  flint_rt_put_i64(flint_rt_volatile_read(b));\
}}
main();\n"
    );
    // A hosted build answers with the register's trap, which is what this test
    // wants: the program checked, so the only diagnostic is the device's own.
    let (out, _status) = check("register_same", &src);
    assert!(
        !out.contains("E_ANNOTATION_MISMATCH") && !out.contains("E_ARGUMENT_TYPE_MISMATCH"),
        "two names for one register must be the same type: {out}"
    );
    let (out, status) = run("register_same", &src);
    assert_eq!(status, 134, "{out}");
}

#[test]
fn an_untyped_accumulator_takes_the_type_of_its_first_push() {
    // An accumulator a program left open takes the type of its first push, so
    // a second push of another type is refused rather than frozen into a block
    // whose elements a reader names as ints. The wildcard the table spells is a
    // move the runtime performs without reading, and this is not that.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}\
fn main(): unit {{\
  let acc = flint_rt_transient_new();\
  let grown = flint_rt_transient_push(acc, 1);\
  let xs: [int] = flint_rt_transient_freeze(grown);\
  flint_rt_put_i64(flint_rt_block_len(xs));\
  nl();\
}}\
main();\n"
    );
    let (out, status) = run("accumulate_inferred", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "1\n");
    let mixed = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}\
fn main(): unit {{\
  let acc = flint_rt_transient_new();\
  let grown = flint_rt_transient_push(acc, 1);\
  let mixed = flint_rt_transient_push(grown, \"one\");\
  let xs: [int] = flint_rt_transient_freeze(mixed);\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_mixed_untyped", &mixed);
    assert_eq!(status, 1, "{out}");
    assert!(
        out.contains("E_ARGUMENT_TYPE_MISMATCH"),
        "a string into an accumulator the first push fixed as int is refused: {out}"
    );
}

#[test]
fn an_accumulator_and_a_register_cannot_be_inferred_into_a_stored_position() {
    // The rule is the same for an annotation and for a value a program did not
    // have to write: a record literal's field, a block literal's element, and
    // an option's payload are all positions.
    let refused = vec![
        (
            "inferred_field",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let r = {{ t: flint_rt_transient_new() }};\
}}\
main();\n"
            ),
            "E_TRANSIENT_NOT_STORABLE",
        ),
        (
            "inferred_element",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let xs = [flint_rt_transient_new()];\
}}\
main();\n"
            ),
            "E_TRANSIENT_NOT_STORABLE",
        ),
        (
            "inferred_payload",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let o = Some(flint_rt_transient_new());\
}}\
main();\n"
            ),
            "E_TRANSIENT_NOT_STORABLE",
        ),
        (
            "inferred_register_field",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let r = {{ reg: flint_rt_volatile_u64(67108864) }};\
}}\
main();\n"
            ),
            "E_VOLATILE_NOT_STORABLE",
        ),
        (
            "inferred_register_element",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let xs = [flint_rt_volatile_u64(67108864)];\
}}\
main();\n"
            ),
            "E_VOLATILE_NOT_STORABLE",
        ),
    ];
    for (name, src, code) in refused {
        let (out, status) = check(name, &src);
        assert_eq!(status, 1, "{out}");
        assert!(
            out.contains(code),
            "{name} must refuse the position the value was inferred into: {out}"
        );
    }
}

#[test]
fn a_program_name_that_begins_like_a_bridge_symbol_is_its_own() {
    // The spec is plain: an identifier beginning `flint_rt_` which the table
    // does not hold is a user name and not a bridge name. The register's three
    // symbols were matched by a prefix, so `flint_rt_volatile_helper` was
    // hijacked and refused with the arity of a symbol nobody called.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_volatile_helper(n: int): int {{ return n + 1; }}\
fn main(): unit {{\
  show(\"mine\", flint_rt_volatile_helper(41));\
}}\
main();\n"
    );
    let (out, status) = run("register_own_name", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "mine=42\n");
}

#[test]
fn a_declaration_of_one_of_the_six_is_refused() {
    // The table spells their shapes with an element type of `never`, because
    // the element type is the program's, so no shape a program writes can agree
    // with the one the checker computes.
    let refused = vec![
        (
            "declare_transient_new",
            format!(
                "{PRELUDE}\
fn flint_rt_transient_new(): transient(never) {{}}\
fn main(): unit {{}}\
main();\n"
            ),
        ),
        (
            "declare_volatile_read",
            format!(
                "{PRELUDE}\
fn flint_rt_volatile_read(word: volatile): int {{}}\
fn main(): unit {{}}\
main();\n"
            ),
        ),
    ];
    for (name, src) in refused {
        let (out, status) = check(name, &src);
        assert_eq!(status, 1, "{out}");
        assert!(
            out.contains("E_RUNTIME_SIGNATURE_MISMATCH"),
            "{name} must refuse the declaration: {out}"
        );
    }
}

#[test]
fn a_program_function_may_not_spell_an_accumulator_of_never() {
    // An accumulator whose elements nothing reads is the same leak a `never`
    // parameter is: a caller hands an accumulator of any element type to a body
    // that pushes values of its own into it.
    let src = "fn f(t: transient(never)): unit { return; }\
fn main(): unit { }\n";
    let (out, status) = check("wildcard_transient", src);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("E_WILDCARD_IN_USER_SIGNATURE"), "{out}");
}

#[test]
fn two_accumulators_do_not_compare_equal() {
    // Two blocks under construction are two addresses, and the emitter's own
    // policy refuses that for a block, a record, and an option.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\
  flint_rt_put_bool(flint_rt_transient_new() == flint_rt_transient_new());\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_equality", &src);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("E_TRANSIENT_ALIASED"), "{out}");
}

#[test]
fn a_nested_accumulator_is_diagnosed_once_and_not_twice() {
    // Pass one collects shapes quietly, so one failure reports one diagnostic.
    let src = "type T = transient(volatile);\
fn main(): unit { }\n";
    let (out, status) = check("nested_once", src);
    assert_eq!(status, 1, "{out}");
    assert_eq!(
        out.matches("E_VOLATILE_NOT_STORABLE").count(),
        1,
        "one failure, one diagnostic: {out}"
    );
}

#[test]
fn an_accumulator_of_an_accumulator_is_refused() {
    // The freeze answers one block with those elements, and a block of
    // accumulators is a block of blocks somebody else may hand on.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\
  let acc: transient(transient(int)) = flint_rt_transient_new();\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_nested", &src);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("E_TRANSIENT_NOT_STORABLE"), "{out}");
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\
  let acc: transient(volatile) = flint_rt_transient_new();\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_registers", &src);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("E_VOLATILE_NOT_STORABLE"), "{out}");
}

#[test]
fn a_register_traps_on_a_machine_with_no_device() {
    // A hosted build answers with a trap rather than a default, because a
    // hosted process has no such memory and an answer for a read that never
    // happened is a claim nobody made. The guest half of the same program is
    // gated by scripts/device-volatile-check.sh.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\
  let reg: volatile = flint_rt_volatile_u64(67108864);\
  flint_rt_volatile_write(reg, 305419896);\
  flint_rt_put_i64(flint_rt_volatile_read(reg));\
  nl();\
}}\
main();\n"
    );
    let (out, status) = run("register_host", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: a device register was reached on a machine with no device\n");
}

#[test]
fn a_register_address_is_a_literal_on_a_closed_list() {
    let refused = vec![
        (
            "register_address",
            format!(
                "{PRELUDE}\
fn main(): unit {{\n  let reg: volatile = flint_rt_volatile_u64(83886080);\
}}\
main();\n"
            ),
            "E_VOLATILE_ADDRESS",
        ),
        (
            "register_computed",
            format!(
                "{PRELUDE}\
fn pick(): int {{ return 67108864; }}\
fn main(): unit {{\n  let reg: volatile = flint_rt_volatile_u64(pick());\
}}\
main();\n"
            ),
            "E_VOLATILE_ADDRESS",
        ),
    ];
    for (name, src, code) in refused {
        let (out, status) = check(name, &src);
        assert_eq!(status, 1, "{out}");
        assert!(out.contains(code), "{name} must refuse the address: {out}");
    }
}

#[test]
fn a_register_is_not_an_int_and_cannot_be_stored() {
    let refused = vec![
        (
            "register_as_int",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let reg: volatile = flint_rt_volatile_u64(67108864);\
  let n: int = reg;\
}}\
main();\n"
            ),
            "E_ANNOTATION_MISMATCH",
        ),
        (
            "register_compared",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let a: volatile = flint_rt_volatile_u64(67108864);\
  let b: volatile = flint_rt_volatile_u64(67108864);\
  flint_rt_put_bool(a == b);\
}}\
main();\n"
            ),
            "E_VOLATILE_COMPARED",
        ),
        (
            "register_field",
            format!(
                "{PRELUDE}\
type Box = {{ reg: volatile }};\
fn main(): unit {{\
  let reg: volatile = flint_rt_volatile_u64(67108864);\
  let b: Box = {{ reg: reg }};\
}}\
main();\n"
            ),
            "E_VOLATILE_NOT_STORABLE",
        ),
        (
            "register_answer",
            format!(
                "{PRELUDE}\
fn make(): volatile {{ return flint_rt_volatile_u64(67108864); }}\
fn main(): unit {{\n  let reg: volatile = make();\
}}\
main();\n"
            ),
            "E_VOLATILE_NOT_STORABLE",
        ),
        (
            "register_element",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let reg: volatile = flint_rt_volatile_u64(67108864);\
  let xs: [volatile] = [reg];\
}}\
main();\n"
            ),
            "E_VOLATILE_NOT_STORABLE",
        ),
    ];
    for (name, src, code) in refused {
        let (out, status) = check(name, &src);
        assert_eq!(status, 1, "{out}");
        assert!(out.contains(code), "{name} must refuse the register: {out}");
    }
}

#[test]
fn an_accumulator_builds_a_block_the_wall_used_to_refuse() {
    // The measured wall is between 500 and 600 for a block built one element
    // at a time. This is the same build through the accumulator.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}
\
fn build(n: int, i: int, acc: transient(int)): [int] {{
\
  if (i >= n) {{
\
    return flint_rt_transient_freeze(acc);
\
  }};
\
  return build(n, i + 1, flint_rt_transient_push(acc, i));
\
}}
\
fn main(): unit {{
\
  let xs: [int] = build(600, 0, flint_rt_transient_new());
\
  flint_rt_put_i64(flint_rt_block_len(xs));
\
  nl();
\
  flint_rt_put_i64((xs)[0]);
\
  nl();
\
  flint_rt_put_i64((xs)[599]);
\
  nl();
\
}}
main();\n"
    );
    let (out, status) = run("accumulate", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "600\n0\n599\n");
}

#[test]
fn an_accumulator_cannot_be_a_return_type_a_field_or_an_element() {
    let refused = vec![
        (
            "accumulate_return",
            format!(
                "{PRELUDE}\
fn make(): transient(int) {{ return flint_rt_transient_new(); }}\
main();\n"
            ),
        ),
        (
            "accumulate_field",
            format!(
                "{PRELUDE}\
type Box = {{ acc: transient(int) }};\
fn main(): unit {{\
  let acc: transient(int) = flint_rt_transient_new();\
  let r: Box = {{ acc: acc }};\
}}\
main();\n"
            ),
        ),
        (
            "accumulate_element",
            format!(
                "{PRELUDE}\
fn main(): unit {{\
  let acc: transient(int) = flint_rt_transient_new();\
  let xs: [transient(int)] = [acc];\
}}\
main();\n"
            ),
        ),
    ];
    for (name, src) in refused {
        let (out, status) = check(name, &src);
        assert_eq!(status, 1, "{out}");
        assert!(
            out.contains("E_TRANSIENT_NOT_STORABLE"),
            "{name} must refuse the accumulator where a program cannot hold one: {out}"
        );
    }
}

#[test]
fn a_push_carries_the_type_of_the_value_it_was_given() {
    // An accumulator that starts with no annotation takes the type of its
    // first push, and a push of the wrong type is refused rather than moved.
    let grows = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}\
fn main(): unit {{\
  let acc = flint_rt_transient_new();\
  let grown = flint_rt_transient_push(acc, 1);\
  let xs: [int] = flint_rt_transient_freeze(grown);\
  flint_rt_put_i64(flint_rt_block_len(xs));\
  nl();\
}}\
main();\n"
    );
    let (out, status) = run("accumulate_infer", &grows);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "1\n");
    let mixed = format!(
        "{PRELUDE}\
fn main(): unit {{\
  let acc: transient(int) = flint_rt_transient_new();\
  let grown = flint_rt_transient_push(acc, \"one\");\
  flint_rt_put_i64(1);\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_mixed", &mixed);
    assert_eq!(status, 1, "{out}");
    assert!(
        out.contains("E_ARGUMENT_TYPE_MISMATCH"),
        "a string into an accumulator of ints is refused: {out}"
    );
}

#[test]
fn an_accumulator_of_nothing_freezes_to_an_empty_block() {
    let src = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}
\
fn main(): unit {{
\
  let xs: [int] = flint_rt_transient_freeze(flint_rt_transient_new());
\
  flint_rt_put_i64(flint_rt_block_len(xs));
\
  nl();
\
}}
main();\n"
    );
    let (out, status) = run("accumulate_empty", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "0\n");
}

#[test]
fn a_second_name_for_one_accumulator_is_refused() {
    let src = format!(
        "{PRELUDE}\
fn flint_rt_block_len(b: [never]): int {{}}\
fn main(): unit {{\
  let acc: transient(int) = flint_rt_transient_new();\
  let grown = flint_rt_transient_push(acc, 1);\
  let xs: [int] = flint_rt_transient_freeze(grown);\
  flint_rt_put_i64(flint_rt_block_len(xs));\
  nl();\
  let more = flint_rt_transient_push(acc, 2);\
}}\
main();\n"
    );
    let (out, status) = check("accumulate_aliased", &src);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("E_TRANSIENT_CONSUMED"), "{out}");
}
#[test]
fn a_computed_float_is_compared_as_a_float() {
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\n\
  show_b(\"lt\", (-0.5 - 10.0) < (-3.0));\n\
  show_b(\"lt_eq\", (10.0 / 4.0) <= 2.5);\n\
  show_b(\"gt_eq\", (10.0 / 4.0) >= 2.5);\n\
  show_b(\"gt\", (2.0 * 3.0) > 5.0);\n\
  show_b(\"lt_false\", (1.5 + 1.5) < (4.0 - 1.0));\n\
  show_b(\"eq\", (10.0 / 4.0) == 2.5);\n\
  show_b(\"ne\", (10.0 / 4.0) != 2.5);\n\
}}\nmain();\n"
    );
    let (out, status) = run("floatbin", &src);
    assert_eq!(status, 0, "{out}");
    for line in [
        "lt=1",
        "lt_eq=1",
        "gt_eq=1",
        "gt=1",
        "lt_false=0",
        "eq=1",
        "ne=0",
    ] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_float_dividing_by_zero_reports_rather_than_answering() {
    let src = format!(
        "{PRELUDE}\
fn flint_rt_text_of_f(v: float): string {{}}\n\
fn main(): unit {{ let z = 10.0 / 0.0; }}\nmain();\n"
    );
    let (out, status) = run("floatdiv", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: division by zero\n");
}

#[test]
fn a_float_that_leaves_the_finite_numbers_reports_rather_than_answering() {
    let src = format!(
        "{PRELUDE}\
fn flint_rt_text_of_f(v: float): string {{}}\n\
fn main(): unit {{ let big = 1e300; let square = big * big; }}\nmain();\n"
    );
    let (out, status) = run("floatovf", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: a float product left the finite numbers\n");
}

#[test]
fn a_negative_zero_is_a_value_the_language_does_not_hold() {
    // Zero has one sign, so a negation of a positive zero traps rather than
    // answering with a value that equals zero and does not print like it.
    let src = format!(
        "{PRELUDE}\
fn flint_rt_text_of_f(v: float): string {{}}\n\
fn main(): unit {{ let z = -0.0; }}\nmain();\n"
    );
    let (out, status) = run("floatnegzero", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: negating a float left the finite numbers\n");
}

#[test]
fn an_int_and_a_float_do_not_mix_without_a_conversion_written_down() {
    let (out, status) = check(
        "floatmix",
        &format!(
            "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let x = 1 + 2.5; }}\nmain();\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("requires int operands, found int and float"),
        "{out}"
    );
}

#[test]
fn a_float_literal_that_is_not_a_number_the_language_holds_is_refused() {
    let (out, status) = check(
        "floatbad",
        &format!(
            "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let x = 1e400; }}\nmain();\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
}

#[test]
fn a_record_holding_an_option_compares_by_the_payload_not_the_address() {
    // The seventh occurrence of the same class: a construct that stores a value
    // one way and reads it another. A descriptor wrote the word kind for an
    // option field, so two blocks holding the same value compared unequal
    // because they lived at two addresses.
    let src = format!(
        "{PRELUDE}\
type Holder = {{ name: string, opt: Option(int) }};\n\
fn main(): unit {{\n\
  let a: Holder = {{ name: \"x\", opt: Some(1) }};\n\
  let b: Holder = {{ name: \"x\", opt: Some(1) }};\n\
  let c: Holder = {{ name: \"x\", opt: Some(2) }};\n\
  let d: Holder = {{ name: \"x\", opt: None }};\n\
  show(\"same\", if a == b {{ 1; }} else {{ 0; }});\n\
  show(\"differs\", if a == c {{ 1; }} else {{ 0; }});\n\
  show(\"absent\", if a == d {{ 1; }} else {{ 0; }});\n\
  show(\"both_absent\", if d == d {{ 1; }} else {{ 0; }});\n\
}}\nmain();\n"
    );
    let (out, status) = run("recopt", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["same=1", "differs=0", "absent=0", "both_absent=1"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_record_holding_a_block_compares_value_by_value() {
    // The descriptor wrote the word kind for a block field too, and a block is
    // a pointer the same way an option is.
    let src = format!(
        "{PRELUDE}\
type Holder = {{ name: string, items: [int] }};\n\
fn main(): unit {{\n\
  let a: Holder = {{ name: \"x\", items: [1, 2] }};\n\
  let b: Holder = {{ name: \"x\", items: [1, 2] }};\n\
  let c: Holder = {{ name: \"x\", items: [1, 3] }};\n\
  show(\"same\", if a == b {{ 1; }} else {{ 0; }});\n\
  show(\"differs\", if a == c {{ 1; }} else {{ 0; }});\n\
}}\nmain();\n"
    );
    let (out, status) = run("recblk", &src);
    assert_eq!(status, 0, "{out}");
    assert!(out.contains("same=1"), "{out}");
    assert!(out.contains("differs=0"), "{out}");
}

#[test]
fn a_bare_none_takes_its_type_from_the_value_it_is_compared_with() {
    // A None with no annotation had no type to check against, so `x == None` was
    // refused. The left side of a comparison now names the type the right side
    // is checked against.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\n\
  let some: Option(int) = Some(1);\n\
  let none: Option(int) = None;\n\
  show(\"same\", if some == None {{ 1; }} else {{ 0; }});\n\
  show(\"absent\", if none == None {{ 1; }} else {{ 0; }});\n\
  show(\"other_side\", if None == none {{ 1; }} else {{ 0; }});\n\
}}\nmain();\n"
    );
    let (out, status) = run("noneeq", &src);
    assert_eq!(status, 0, "{out}");
    for line in ["same=0", "absent=1", "other_side=1"] {
        assert!(out.contains(line), "{out}");
    }
}

#[test]
fn a_match_needs_one_arm_of_each_kind() {
    // A match with one arm answers for half the values of its subject, so it
    // is refused with a diagnostic rather than left to the code generator,
    // which had nothing to run for the missing case.
    let (out, status) = check(
        "matchone",
        &format!(
            "{PRELUDE}let present: Option(int) = Some(1);\n\
             let only = match present {{ Some(v) => v }};\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_MATCH_ARMS_MISMATCH"), "{out}");

    let (out, status) = check(
        "matchtwo",
        &format!(
            "{PRELUDE}let present: Option(int) = Some(1);\n\
             let only = match present {{ None => 0, None => 1 }};\n"
        ),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_MATCH_ARMS_MISMATCH"), "{out}");
}

#[test]
fn a_match_runs_the_arm_that_matches_whatever_order_the_arms_are_in() {
    // The order the arms are written in is not part of the language. A match
    // with the present arm first is the same match.
    let src = format!(
        "{PRELUDE}\
fn main(): unit {{\n\
  let present: Option(int) = Some(41);\n\
  let absent: Option(int) = None;\n\
  let one = match present {{ Some(v) => v, None => 0 - 1 }};\n\
  let two = match absent {{ Some(v) => v, None => 0 - 1 }};\n\
  show(\"present\", one);\n\
  show(\"absent\", two);\n\
}}\nmain();\n"
    );
    let (out, status) = run("matchorder", &src);
    assert_eq!(status, 0, "{out}");
    assert!(out.contains("present=41"), "{out}");
    assert!(out.contains("absent=-1"), "{out}");
}

#[test]
fn equality_binds_looser_than_a_comparison() {
    // The specification's table puts `==` and `!=` a level below `<`, `<=`, `>`,
    // and `>=`, so `1 == 2 < 3` reads the comparison first. The refusal names
    // the side that held the bool, and that is the grouping.
    let (out, status) = check(
        "precedence",
        &format!("{PRELUDE}let b = 1 == 2 < 3;\n"),
    );
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("E_EQUALITY_OPERAND_MISMATCH"), "{out}");
    assert!(out.contains("found int and bool"), "{out}");
}

#[test]
fn the_conformance_suite_holds_every_boundary_it_states() {
    // The boundaries: the arithmetic limits, the escapes, the nesting depth, the
    // empty cases, and the two ends of a comparison.
    let path = workspace().join("examples/stress/conformance.fl");
    let output = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .output()
        .expect("the driver runs");
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    let status = output.status.code().unwrap_or(-1);
    assert_eq!(status, 0, "{out}");
    assert_eq!(out, "every boundary held\n");
}

#[test]
fn a_format_writes_the_canonical_source_back() {
    // The printer is the language's own, so a formatted file is the one the
    // compiler would print and reparse, and a program that rounds-trips once is
    // stable after that.
    let path = workspace().join("target").join("flint-tests").join("fmt");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("fmt.fl");
    // Written the way a hand-written file reads: two statements on one line.
    std::fs::write(
        &file,
        "fn a(): int { return 1; }\nfn main(): unit { let x = a(); }\nmain();\n",
    )
    .expect("write the source");
    let output = Command::new(driver())
        .arg("--format")
        .arg(&file)
        .output()
        .expect("the driver runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = std::fs::read_to_string(&file).expect("read it back");
    assert_eq!(
        printed,
        "fn a(): int {\n    return 1;\n}\nfn main(): unit {\n    let x = a();\n}\nmain();\n"
    );

    // A second format changes nothing.
    let output = Command::new(driver())
        .arg("--format")
        .arg(&file)
        .output()
        .expect("the driver runs");
    assert!(output.status.success());
    assert_eq!(
        printed,
        std::fs::read_to_string(&file).expect("read it back")
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_format_keeps_every_comment_where_the_program_wrote_it() {
    // A comment is prose a program carries, so the printer puts it back. Eleven
    // lines of corpus were destroyed by a formatter that dropped them, and this
    // is the test that keeps it from happening again.
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("fmtcomment");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("fmtcomment.fl");
    let source = "// The leading comment.
fn a(): int {
  return 1; // the trailing one
}
// The last one.
a();
";
    std::fs::write(&file, source).expect("write the source");
    let output = Command::new(driver())
        .arg("--format")
        .arg(&file)
        .output()
        .expect("the driver runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = std::fs::read_to_string(&file).expect("read it back");
    for comment in [
        "// The leading comment.",
        "// the trailing one",
        "// The last one.",
    ] {
        assert!(
            printed.contains(comment),
            "{comment} is missing from:{printed}"
        );
    }
    // A comment in the middle lands before the statement it explains.
    let leading_at = printed
        .find("// The leading comment.")
        .expect("the leading comment");
    let fn_at = printed.find("fn a()").expect("the function");
    assert!(leading_at < fn_at, "the leading comment moved:{printed}");
    let last_at = printed.find("// The last one.").expect("the last comment");
    let call_at = printed.find("a();").expect("the call");
    assert!(last_at < call_at, "the last comment moved:{printed}");
    // And the formatted file is stable.
    let output = Command::new(driver())
        .arg("--fmt-check")
        .arg(&file)
        .output()
        .expect("the driver runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_format_check_reports_a_file_that_is_not_canonical() {
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("fmtcheck");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("fmtcheck.fl");
    std::fs::write(&file, "fn a(): int { return 1; }\na();\n").expect("write the source");
    let output = Command::new(driver())
        .arg("--fmt-check")
        .arg(&file)
        .output()
        .expect("the driver runs");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("is not canonical"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // A check writes nothing.
    assert_eq!(
        std::fs::read_to_string(&file).expect("read it back"),
        "fn a(): int { return 1; }\na();\n"
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn the_whole_corpus_reads_canonically() {
    // The gate over every Flint file in the repository. A corpus that drifts from
    // its own printer is a corpus whose formatting no test covers.
    let root = workspace();
    let mut programs = Vec::new();
    for dir in ["examples"] {
        let mut stack = vec![root.join(dir)];
        while let Some(at) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&at) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|ext| ext == "fl") {
                    programs.push(path);
                }
            }
        }
    }
    programs.sort();
    assert!(
        programs.len() >= 40,
        "expected a corpus, found {}",
        programs.len()
    );
    let mut wrong = Vec::new();
    for program in &programs {
        let output = Command::new(driver())
            .arg("--fmt-check")
            .arg(program)
            .output()
            .expect("the driver runs");
        if !output.status.success() {
            wrong.push(program.display().to_string());
        }
    }
    assert!(
        wrong.is_empty(),
        "{} files are not canonical: {:?}",
        wrong.len(),
        wrong.first()
    );
}

/// A session's input, written to a file beside the workspace.
fn session_input(lines: &str) -> PathBuf {
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("session");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("in.txt");
    std::fs::write(&file, lines).expect("write the input");
    file
}

#[test]
fn a_session_answers_each_line_and_keeps_what_it_declared() {
    // A session is a program that grows. The language has no mutable state, so
    // there is no process to carry one: every line a declaration makes is kept,
    // and the next line is checked against the program those declarations spell.
    //
    // One session answers every line below, because two sessions in one process
    // share a pipe and a driver answers with the other one's program.
    let input = "let xs = [10, 20, 30];\nxs[1]\nlet f = 2.5;\nf * 2.0\n\"a\" + \"b\"\nundefined_name\nxs[0]\n:quit\n";
    let output = Command::new(driver())
        .arg("--repl")
        .stdin(std::process::Stdio::from(
            std::fs::File::open(session_input(input)).expect("the input file"),
        ))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(workspace())
        .output()
        .expect("the driver runs");
    let out = String::from_utf8_lossy(&output.stdout).to_string();
    assert_eq!(output.status.code(), Some(0), "{out}");
    // Each value the line names, in the order the lines were typed.
    let answers: Vec<&str> = out
        .lines()
        .filter(|line| !line.starts_with("flint") && !line.starts_with("E_"))
        .collect();
    assert_eq!(answers, vec!["20", "5.000000", "ab", "10"], "{out}");
    // And a line the checker refuses answers with its diagnostic, counted
    // against the line that was typed rather than the program it sits in.
    assert!(
        out.contains("E_UNKNOWN_NAME at 1:20: `undefined_name` is not declared"),
        "{out}"
    );
}

#[test]
fn negating_the_minimum_quiet_integer_traps() {
    // The one value a negation cannot answer, because its positive counterpart
    // is outside the type. The trap is the answer rather than a wrapped one.
    let src = format!("{PRELUDE}fn id(x: int): int {{ return x; }}\nlet m = id(0 - 9223372036854775807 - 1);\nlet n = -m;\n");
    let (out, status) = run("negmin", &src);
    assert_eq!(status, 134, "{out}");
    assert_eq!(out, "flint: integer overflow\n");
}

#[test]
fn an_if_holding_values_prints_on_one_line() {
    // An arm that holds one expression is a value, not a block. Expanding it
    // made the most common shape of the language unreadable, and the canonical
    // printer is what a formatter and a tutorial both read.
    let src = format!("{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let s = if (1 < 0) {{ -1 }} else if (1 == 0) {{ 0 }} else {{ 1 }}; }}\nmain();\n");
    let (out, status) = run("ifcompact", &src);
    assert_eq!(status, 0, "{out}");
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("ifcompact");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("ifcompact.fl");
    std::fs::write(&file, &src).expect("write the source");
    let output = Command::new(driver())
        .arg(&file)
        .arg("--print")
        .output()
        .expect("the driver runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        printed.contains("let s = if (1 < 0) { -1 } else if (1 == 0) { 0 } else { 1 };"),
        "{printed}"
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn an_if_holding_statements_still_expands() {
    // The rule is about the arm's own body. A `return` is a statement, so it
    // expands, and the semicolon the statement needs is still there.
    let src = format!(
        "{PRELUDE}fn sign(c: int): int {{ if (c < 0) {{ return -1; }}; return 1; }}\nsign(0);\n"
    );
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("ifexpand");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("ifexpand.fl");
    std::fs::write(&file, &src).expect("write the source");
    let output = Command::new(driver())
        .arg(&file)
        .arg("--print")
        .output()
        .expect("the driver runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        printed.contains("if (c < 0) {\n        return -1;\n    };"),
        "{printed}"
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_condition_is_bounded_by_parens_and_a_value_arm_carries_no_semicolon() {
    // The surface as it now reads: a condition parenthesised, so an else-if
    // chain reads as separate conditions, and a value arm holding no semicolon,
    // because a value is not a statement.
    let src = format!("{PRELUDE}fn sign(c: int): int {{ if (c < 0) {{ -1 }} else if (c == 0) {{ 0 }} else {{ 1 }} }}\nfn main(): unit {{ show(\"v\", sign(-5)); }}\nmain();\n");
    let (out, status) = run("parens", &src);
    assert_eq!(status, 0, "{out}");
    assert!(out.contains("v=-1"), "{out}");

    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("parens");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("parens.fl");
    std::fs::write(&file, &src).expect("write the source");
    let output = Command::new(driver())
        .arg(&file)
        .arg("--print")
        .output()
        .expect("the driver runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        printed.contains("if (c < 0) { -1 } else if (c == 0) { 0 } else { 1 }"),
        "{printed}"
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_statement_arm_still_expands_and_keeps_its_semicolon() {
    // The rule reads the arm's own body. A `return` is a statement, so it
    // expands, and the semicolon the statement needs is still there.
    let src = format!(
        "{PRELUDE}fn sign(c: int): int {{ if (c < 0) {{ return -1; }}; return 1; }}\nsign(-5);\n"
    );
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("parensstmt");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("parensstmt.fl");
    std::fs::write(&file, &src).expect("write the source");
    let output = Command::new(driver())
        .arg(&file)
        .arg("--print")
        .output()
        .expect("the driver runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(
        printed.contains("if (c < 0) {\n        return -1;\n    };"),
        "{printed}"
    );
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_function_declaring_it_cannot_return_must_not_return_a_value() {
    // The rule that lets a declared never accept any type is what a runtime
    // declaration needs for the parameters it moves without reading, and it is
    // exactly wrong at a return: a path that answers a string was never
    // unreachable, and the caller reads the value as whatever it named.
    let src = format!("{PRELUDE}fn lie(): never {{ return \"actually a string\"; }}\nfn main(): unit {{ let x = lie(); }}\nmain();\n");
    let (out, status) = check("neverlie", &src);
    assert_ne!(status, 0, "{out}");
    assert!(
        out.contains("the body of this function cannot return a value, found string"),
        "{out}"
    );
}

#[test]
fn a_runtime_declaration_still_spells_a_wildcard_param() {
    // The bridge table names a parameter the runtime moves without reading, and
    // a program declares it as the type it holds. The leak fix must not close
    // that door.
    let src = format!("{PRELUDE}fn flint_rt_keyed_put(entries: [never], entry: never): [never] {{}}\ntype E = {{ key: string, value: int }};\nfn main(): unit {{ let t = flint_rt_keyed_put([], {{ key: \"a\", value: 1 }}); let s: [E] = t; }}\nmain();\n");
    let (out, status) = run("wildcard", &src);
    assert_eq!(status, 0, "{out}");
}

#[test]
fn a_left_deep_expression_does_not_exhaust_the_compilers_stack() {
    // The parser, the checker, and the printer all recurse over the tree they
    // are handed, and a thousand additions is one tree. The default stack
    // carried about six hundred frames before the runtime aborted the process
    // with no diagnostic, which is the one outcome the language promises never
    // to produce.
    let body = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let x = {}1; }}\nmain();\n",
        "1 + ".repeat(1500)
    );
    let (out, status) = run("deepadd", &body);
    assert_eq!(status, 0, "{out}");
}

#[test]
fn a_left_deep_expression_prints_canonically() {
    // The printer walks the same tree, so the canonical form is where the crash
    // showed first for a program that ran.
    let body = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let x = {}1; }}\nmain();\n",
        "1 + ".repeat(1500)
    );
    let path = workspace()
        .join("target")
        .join("flint-tests")
        .join("deepprint");
    std::fs::create_dir_all(&path).expect("create the test dir");
    let file = path.join("deepprint.fl");
    std::fs::write(&file, &body).expect("write the source");
    let output = Command::new(driver())
        .arg(&file)
        .arg("--print")
        .output()
        .expect("the driver runs");
    assert!(output.status.success());
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(printed.contains("let x ="), "{printed}");
    assert!(printed.contains("+ 1;"), "{printed}");
    std::fs::remove_dir_all(&path).ok();
}

#[test]
fn a_declaration_that_refers_to_itself_is_a_value_the_program_can_walk() {
    // A list is a record whose tail is a block of itself. The declaration used
    // to be unfolded, one level per path, so two spellings of one type landed on
    // different shapes and neither compiled. The self-reference now names the
    // declaration, and a walk goes as deep as the program goes.
    let src = format!(
        "{PRELUDE}type Cell = {{ head: int, tail: [Cell] }};\n\
         fn cons(v: int, rest: [Cell]): [Cell] {{ return [{{ head: v, tail: rest }}]; }}\n\
         fn count(xs: [Cell]): int {{\n\
         \x20 if flint_rt_block_len(xs) == 0 {{ return 0; }};\n\
         \x20 return 1 + count(xs[0].tail);\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 let three = cons(1, cons(2, cons(3, [])));\n\
         \x20 show(\"count\", count(three));\n\
         \x20 show(\"third\", three[0].tail[0].tail[0].head);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("recursive_cell", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["count=3", "third=3"],
        "{out}"
    );
}

#[test]
fn a_declaration_that_refers_to_itself_holds_at_every_depth_the_program_walks() {
    // A branch is an option of the same declaration, so the walk and the build
    // both recurse through the name rather than through a shape that stops.
    let src = format!(
        "{PRELUDE}type Node = {{ v: int, next: Option(Node) }};\n\
         fn depth(n: Option(Node), i: int): int {{\n\
         \x20 match n {{ None => i, Some(m) => depth(m.next, i + 1), }};\n\
         }}\n\
         fn chain(n: int): Option(Node) {{\n\
         \x20 if n == 0 {{\n\
         \x20\x20 let last: Option(Node) = None;\n\
         \x20\x20 return last;\n\
         \x20 }};\n\
         \x20 let rest = chain(n - 1);\n\
         \x20 let made: Option(Node) = Some({{ v: n, next: rest }});\n\
         \x20 return made;\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 show(\"three\", depth(chain(3), 0));\n\
         \x20 show(\"ten\", depth(chain(10), 0));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("recursive_node", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["three=3", "ten=10"],
        "{out}"
    );
}

#[test]
fn a_declaration_that_does_not_refer_to_itself_stays_its_shape() {
    // A declaration without a self-reference is its shape, so a program that
    // spells the fields out inline and one that names the declaration compare
    // equal. Making every declaration nominal broke this, and the nesting suite
    // reported it as a refused comparison between a name and its own fields.
    let src = format!(
        "{PRELUDE}type Inner = {{ n: int }};\n\
         type Middle = {{ label: string, inner: Inner }};\n\
         fn same(a: Middle, b: Middle): bool {{ return a == b; }}\n\
         fn main(): unit {{\n\
         \x20 let a: Middle = {{ label: \"same\", inner: {{ n: 5 }} }};\n\
         \x20 show_b(\"named\", same(a, a));\n\
         \x20 show_b(\"inline\", a == {{ inner: {{ n: 5 }}, label: \"same\" }});\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("plain_alias", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["named=1", "inline=1"],
        "{out}"
    );
}

#[test]
fn a_block_literal_takes_its_element_type_from_the_annotation() {
    // A record nested in a block literal fills a field of its own from the
    // block's element type, so an empty block inside a recursive declaration
    // answers rather than asking for a shape it cannot infer.
    let src = format!(
        "{PRELUDE}type Cell = {{ head: int, tail: [Cell] }};\n\
         fn cons(v: int, rest: [Cell]): [Cell] {{ return [{{ head: v, tail: rest }}]; }}\n\
         fn main(): unit {{\n\
         \x20 let made: [Cell] = [{{ head: 7, tail: [] }}];\n\
         \x20 show(\"head\", made[0].head);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("annotated_block", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["head=7"],
        "{out}"
    );
}

#[test]
fn two_records_of_one_type_compare_equal_whatever_order_they_were_written() {
    // A comparison reads one descriptor and applies each offset to both blocks,
    // so the right side must be laid out where the left's descriptor looks. The
    // emitter used to evaluate the right side with no expected type, so a
    // literal spelled in a different order landed under the wrong offsets and
    // two equal records compared unequal.
    let src = format!(
        "{PRELUDE}type R = {{ a: int, b: int }};\n\
         fn main(): unit {{\n\
         \x20 let x: R = {{ a: 1, b: 2 }};\n\
         \x20 show_b(\"written_the_same\", x == {{ a: 1, b: 2 }});\n\
         \x20 show_b(\"written_the_other_way\", x == {{ b: 2, a: 1 }});\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("record_order_eq", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["written_the_same=1", "written_the_other_way=1"],
        "{out}"
    );
}

#[test]
fn two_declarations_of_the_same_fields_compare_equal() {
    // The checker sorts a record's fields by name, so two declarations of one
    // field set are the same type whatever order either spelled. The emitter
    // kept the declared order, so the two values held their fields at different
    // offsets and a comparison said they differed while a field read said they
    // matched.
    let src = format!(
        "{PRELUDE}type A = {{ x: int, y: int }};\n\
         type B = {{ y: int, x: int }};\n\
         fn same(a: A, b: B): bool {{ return a == b; }}\n\
         fn main(): unit {{\n\
         \x20 let p: A = {{ x: 1, y: 2 }};\n\
         \x20 let q: B = {{ x: 1, y: 2 }};\n\
         \x20 show_b(\"same_values\", same(p, q));\n\
         \x20 show_b(\"field_reads_agree\", p.x == q.x);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("alias_order_eq", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["same_values=1", "field_reads_agree=1"],
        "{out}"
    );
}

#[test]
fn a_keyed_block_reads_its_key_from_the_field_the_record_names() {
    // A record's fields sit at fixed offsets in name order, so a key is not the
    // first word of a record unless the program named it `key`. The keyed calls
    // now carry the offset of the `key` field, which is what lets a key sit
    // anywhere in the declaration and still be read.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}\n\
         fn flint_rt_keyed_index(e: [never], k: string): int {{}}\n\
         fn flint_rt_keyed_put(e: [never], entry: never): [never] {{}}\n\
         type Word = {{ key: string, count: int }};\n\
         fn main(): unit {{\n\
         \x20 let one: [Word] = flint_rt_keyed_put([], {{ key: \"the\", count: 1 }});\n\
         \x20 show(\"len\", flint_rt_block_len(one));\n\
         \x20 show(\"index\", flint_rt_keyed_index(one, \"the\"));\n\
         \x20 show(\"absent\", flint_rt_keyed_index(one, \"cat\"));\n\
         \x20 show(\"count\", one[0].count);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("keyed_offset", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["len=1", "index=0", "absent=-1", "count=1"],
        "{out}"
    );
}

#[test]
fn a_keyed_block_whose_element_names_no_key_is_refused() {
    // The offset is read off the element's own type, so an element with no
    // `key` field has no key to read, and the compiler says so rather than
    // reading the first word as if it were a pointer.
    let src = format!(
        "{PRELUDE}fn flint_rt_keyed_index(e: [never], k: string): int {{}}\n\
         type Row = {{ left: string, right: string }};\n\
         fn main(): unit {{\n\
         \x20 let one: [Row] = [{{ left: \"a\", right: \"b\" }}];\n\
         \x20 show(\"index\", flint_rt_keyed_index(one, \"a\"));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("keyed_no_key", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("names no `key` field"), "{out}");
}

#[test]
fn the_recursive_record_the_reference_writes_answers_as_it_claims() {
    // The reference's own worked example, run. A claim in the document that
    // stops holding fails here rather than aging quietly.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}\n\
         type Cell = {{ head: int, tail: [Cell] }};\n\
         fn cons(v: int, rest: [Cell]): [Cell] {{\n\
         \x20 return [{{ head: v, tail: rest }}];\n\
         }}\n\
         fn count(xs: [Cell]): int {{\n\
         \x20 if flint_rt_block_len(xs) == 0 {{ return 0; }};\n\
         \x20 return 1 + count(xs[0].tail);\n\
         }}\n\
         let three = cons(1, cons(2, cons(3, [])));\n\
         fn main(): unit {{\n\
         \x20 show(\"count\", count(three));\n\
         \x20 show(\"second\", three[0].tail[0].head);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("doc_recursive", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["count=3", "second=2"],
        "{out}"
    );
}

#[test]
fn a_binary_operator_evaluates_its_operands_in_the_order_they_are_written() {
    // The order a program writes is the order it observes, because a bridge
    // call prints while it runs. The emitter used to evaluate the right operand
    // first, so `a + b` observed b's effect before a's, and `a + b * c` observed
    // c, b, a.
    let src = format!(
        "{PRELUDE}fn speak(s: string): int {{ flint_rt_put_str(s); flint_rt_put_str(\" \"); return 1; }}\n\
         fn main(): unit {{\n\
         \x20 let a = speak(\"aa\") + speak(\"bb\") + speak(\"cc\");\n\
         \x20 nl();\n\
         \x20 let b = speak(\"dd\") * speak(\"ee\");\n\
         \x20 nl();\n\
         \x20 let c = speak(\"ff\") - speak(\"gg\");\n\
         \x20 nl();\n\
         \x20 let d = speak(\"hh\") < speak(\"ii\");\n\
         \x20 nl();\n\
         \x20 let e = speak(\"jj\") + speak(\"kk\") * speak(\"ll\");\n\
         \x20 nl();\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("binary_order", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["aa bb cc ", "dd ee ", "ff gg ", "hh ii ", "jj kk ll ",],
        "{out}"
    );
}

#[test]
fn a_string_concatenation_evaluates_its_operands_in_the_order_they_are_written() {
    // The string path carries pair words for both sides, and it had the same
    // reversed order as the word path.
    let src = format!(
        "{PRELUDE}fn speak(s: string): string {{ flint_rt_put_str(s); flint_rt_put_str(\" \"); return s; }}\n\
         fn main(): unit {{\n\
         \x20 let a = speak(\"aa\") + speak(\"bb\");\n\
         \x20 nl();\n\
         \x20 let b = speak(\"cc\") < speak(\"dd\");\n\
         \x20 nl();\n\
         \x20 let c = speak(\"ee\") == speak(\"ff\");\n\
         \x20 nl();\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("string_order", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["aa bb ", "cc dd ", "ee ff "],
        "{out}"
    );
}

#[test]
fn a_function_may_not_declare_a_parameter_the_runtime_moves_without_reading() {
    // `never` and `[never]` are the shapes a runtime table spells for a word it
    // moves without reading, and both accept any type at a call. A declaration
    // the program itself defines spells the types it holds, or a caller could
    // hand a string to a body that reads it as an int.
    let src = format!("{PRELUDE}fn leak(x: never): int {{ let y: int = x; return y; }}\n");
    let (out, status) = check("never_param", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("the shape a runtime table uses"), "{out}");

    let block = format!("{PRELUDE}fn hold(xs: [never]): int {{ return 0; }}\n");
    let (out, status) = check("never_block", &block);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("the shape a runtime table uses"), "{out}");

    let back = format!("{PRELUDE}fn make(): never {{ return 1; }}\n");
    let (out, status) = check("never_ret", &back);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("the shape a runtime table uses"), "{out}");
}

#[test]
fn a_runtime_declaration_still_spells_a_wildcard_parameter() {
    // The rule above must not close the door the bridge walks through: a
    // declaration of a runtime symbol spells the wildcard because the runtime
    // moves the word without reading it.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}\n\
         fn flint_rt_keyed_put(e: [never], entry: never): [never] {{}}\n\
         type Entry = {{ key: string, value: int }};\n\
         fn main(): unit {{\n\
         \x20 let one: [Entry] = flint_rt_keyed_put([], {{ key: \"a\", value: 1 }});\n\
         \x20 show(\"len\", flint_rt_block_len(one));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("bridge_wildcard", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["len=1"],
        "{out}"
    );
}

#[test]
fn a_tree_is_one_expression_rather_than_a_stack_of_bindings() {
    // The expected type travels from the annotation, through Some, into the
    // record literal, and down into the fields, which is what lets an inner
    // None learn what it can hold. Before that, `Some` checked its payload with
    // no expectation at all, so a tree had to be built one binding at a time
    // and an inner None was refused with "None has no payload".
    let src = format!(
        "{PRELUDE}type Tree = {{ v: int, l: Option(Tree), r: Option(Tree) }};\n\
         fn sum(t: Option(Tree)): int {{\n\
         \x20 match t {{\n\
         \x20\x20 None => 0,\n\
         \x20\x20 Some(n) => n.v + sum(n.l) + sum(n.r),\n\
         \x20 }};\n\
         }}\n\
         fn leaves(t: Option(Tree)): int {{\n\
         \x20 match t {{\n\
         \x20\x20 None => 0,\n\
         \x20\x20 Some(n) => {{\n\
         \x20\x20\x20 let l = leaves(n.l);\n\
         \x20\x20\x20 let r = leaves(n.r);\n\
         \x20\x20\x20 if l + r == 0 {{ return 1; }};\n\
         \x20\x20\x20 return l + r;\n\
         \x20\x20 }},\n\
         \x20 }};\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 let inline: Option(Tree) = Some({{\n\
         \x20\x20 v: 1,\n\
         \x20\x20 l: Some({{ v: 2, l: Some({{ v: 4, l: None, r: None }}), r: None }}),\n\
         \x20\x20 r: Some({{ v: 3, l: None, r: None }}),\n\
         \x20 }});\n\
         \x20 show(\"sum\", sum(inline));\n\
         \x20 show(\"leaves\", leaves(inline));\n\
         \x20 show(\"single\", sum(Some({{ v: 9, l: None, r: None }})));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("tree_expr", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["sum=10", "leaves=2", "single=9"],
        "{out}"
    );
}

#[test]
fn a_node_cannot_hold_itself_because_a_value_cannot_name_an_identity() {
    // A cycle would need a node to hold a reference to a node that already
    // exists, and the language has no such reference: a value is either a word
    // or a block, and every literal allocates afresh. The attempt is refused,
    // which is the one outcome that is not a wrong answer.
    let src = format!(
        "{PRELUDE}type Node = {{ name: string, edges: [Node] }};\n\
         fn main(): unit {{\n\
         \x20 let a: Node = {{ name: \"a\", edges: [a] }};\n\
         }}\n\
         main();\n"
    );
    let (out, status) = check("cycle", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("`a` is not declared"), "{out}");
}

#[test]
fn a_function_that_answers_unit_may_leave_with_a_bare_return() {
    // A unit path has to be able to leave. `return 0;` is a type error, and
    // there is no unit literal, so the only escape has been to return the value
    // of a call that answers unit, which reads as "return the newline".
    let src = format!(
        "{PRELUDE}fn pick(n: int): unit {{\n\
         \x20 if n > 0 {{ return; }};\n\
         \x20 say(\"none\");\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 pick(1);\n\
         \x20 pick(0);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("unit_return", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["none"],
        "{out}"
    );
}

#[test]
fn a_bare_return_from_a_function_that_answers_a_value_is_refused() {
    // The bare return is the unit path only. A function that answers something
    // has no value to leave with.
    let src = format!("{PRELUDE}fn f(): int {{ return; }}\n");
    let (out, status) = check("bare_return_value", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("must answer"), "{out}");
}

#[test]
fn a_block_of_options_takes_its_element_type_from_the_element_that_names_one() {
    // `[None, Some(1)]` holds one type, and one of its elements names it. A
    // block literal's element type used to come from its first element alone,
    // so a leading `None` left the whole block with nothing to be.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{\n\
         \x20 let xs: [Option(int)] = [None, Some(1), None];\n\
         \x20 show(\"len\", flint_rt_block_len(xs));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("block_of_options", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["len=3"],
        "{out}"
    );
    let inferred = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{\n\
         \x20 let ys = [None, Some(2)];\n\
         \x20 let n = flint_rt_block_len(ys);\n\
         \x20 show(\"len\", n);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("block_of_options_inferred", &inferred);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["len=2"],
        "{out}"
    );
}

#[test]
fn a_none_whose_payload_nothing_names_is_told_where_to_write_it() {
    // A `None` is typed by what the surrounding program names. When nothing
    // reachable names it, the message has to say so and say what to write,
    // because "None has no payload" reads like a rule about None rather than a
    // hole in this one place.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_len(b: [never]): int {{}}
fn main(): unit {{ let x = None; }}\nmain();\n"
    );
    let (out, status) = check("none_unnamed", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("Option("), "{out}");
}

#[test]
fn a_let_some_reads_a_payload_and_leaves_when_there_is_none() {
    // The walk that reads a branch, without five nested matches. The else
    // block leaves through the unit return the first unit added, so the path
    // with no payload has somewhere to go in a function that answers unit.
    let src = format!(
        "{PRELUDE}type Tree = {{ v: int, l: Option(Tree), r: Option(Tree) }};\n\
         fn leftmost(t: Option(Tree)): int {{\n\
         \x20 let Some(a) = t else {{ return 0 - 1; }};\n\
         \x20 let Some(b) = a.l else {{ return 0 - 1; }};\n\
         \x20 let Some(c) = b.l else {{ return 0 - 1; }};\n\
         \x20 return c.v;\n\
         }}\n\
         fn build(n: int, seed: int): Option(Tree) {{\n\
         \x20 if n == 0 {{ return Some({{ v: seed, l: None, r: None }}); }};\n\
         \x20 let l = build(n - 1, seed * 2);\n\
         \x20 let r = build(n - 1, seed * 2 + 1);\n\
         \x20 return Some({{ v: seed, l: l, r: r }});\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 show(\"deep\", leftmost(build(4, 1)));\n\
         \x20 show(\"leaf\", leftmost(Some({{ v: 1, l: None, r: None }})));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("let_some_walk", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        // Three levels down: the root, its left, that left's left. A tree built
        // to depth five has those values 1, 2, 4.
        vec!["deep=4", "leaf=-1"],
        "{out}"
    );
}

#[test]
fn a_let_some_reads_a_payload_in_a_function_that_answers_unit() {
    // The point of the unit return: a function that answers unit can leave the
    // absent path with a bare return instead of returning the answer of a call
    // that happens to answer unit.
    let src = format!(
        "{PRELUDE}type Tree = {{ v: int, l: Option(Tree) }};\n\
         fn report(t: Option(Tree), depth: int): unit {{\n\
         \x20 let Some(n) = t else {{ return; }};\n\
         \x20 say(\"a node\");\n\
         \x20 report(n.l, depth + 1);\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 let one: Option(Tree) = Some({{ v: 1, l: Some({{ v: 2, l: None }}) }});\n\
         \x20 report(one, 0);\n\
         \x20 report(None, 0);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("let_some_unit", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["a node", "a node"],
        "{out}"
    );
}

#[test]
fn a_let_some_whose_initializer_is_not_an_option_is_refused() {
    let src =
        format!("{PRELUDE}fn main(): unit {{ let Some(a) = 1 else {{ return; }}; }}\nmain();\n");
    let (out, status) = check("let_some_not_option", &src);
    assert_ne!(status, 0, "{out}");
    assert!(out.contains("reads an option"), "{out}");
}

#[test]
fn a_let_inside_a_match_arm_leaves_the_outer_binding_alone() {
    // The match subject runs first and its block waits in one word while the
    // arms run. That word used to sit four past the scratch the match reserved,
    // so a `Some` block pointer landed on the frame's first local slot and a
    // `let` inside an arm read back an address. The layout now puts the subject
    // at the depth it was given and each arm above the word that holds the
    // block.
    let src = format!(
        "{PRELUDE}fn main(): unit {{\n\
         \x20 let x = 1;\n\
         \x20 let answer = match Some(41) {{\n\
         \x20\x20 None => 0,\n\
         \x20\x20 Some(v) => {{ let w = 9; v + w }},\n\
         \x20 }};\n\
         \x20 show(\"answer\", answer);\n\
         \x20 show(\"x\", x);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("match_arm_slot", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["answer=50", "x=1"],
        "{out}"
    );
}

/// Run one of the corpus's gated examples with bytes on its standard input.
fn run_example(name: &str, input: &[u8]) -> (String, i32) {
    let path = workspace()
        .join("examples/codegen")
        .join(format!("{name}.fl"));
    let mut child = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the driver runs");
    if let Some(mut pipe) = child.stdin.take() {
        pipe.write_all(input).expect("the input is written");
    }
    let output = child.wait_with_output().expect("the driver answers");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (text, output.status.code().unwrap_or(-1))
}

/// Run a program with bytes on its standard input.
fn run_fed(name: &str, body: &str, input: &[u8]) -> (String, i32) {
    let path = source(name, body);
    let mut child = Command::new(driver())
        .arg(&path)
        .arg("--run")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the driver runs");
    if let Some(mut pipe) = child.stdin.take() {
        pipe.write_all(input).expect("the input is written");
    }
    let output = child.wait_with_output().expect("the driver answers");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (text, output.status.code().unwrap_or(-1))
}

#[test]
fn a_program_reads_a_line_it_was_given_and_answers_back() {
    // Input is the one thing the language has never had: every runtime symbol
    // before it either computed, converted, or printed. A program now reads the
    // bytes it was given.
    let src = format!(
        "{PRELUDE}fn flint_rt_read_line(): Option(string) {{}}\n\
         fn main(): unit {{\n\
         \x20 let Some(line) = flint_rt_read_line() else {{ return; }};\n\
         \x20 say(\"read:\");\n\
         \x20 say(line);\n\
         \x20 show(\"length\", flint_rt_str_len(line));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run_fed("read_line", &src, b"flint\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["read:", "flint", "length=5"],
        "{out}"
    );
}

#[test]
fn a_program_reads_every_line_it_was_given_and_counts_them() {
    let src = format!(
        "{PRELUDE}fn flint_rt_read_line(): Option(string) {{}}\n\
         fn count(i: int): int {{\n\
         \x20 let Some(line) = flint_rt_read_line() else {{ return i; }};\n\
         \x20 if flint_rt_str_len(line) == 0 {{ return i; }};\n\
         \x20 return count(i + 1);\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 show(\"lines\", count(0));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run_fed("read_many", &src, b"one\ntwo\nthree\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["lines=3"],
        "{out}"
    );
}

#[test]
fn a_program_with_nothing_to_read_answers_none_rather_than_an_empty_line() {
    // A guest with nobody typing must finish, not spin. The runtime answers None
    // when no byte ever arrived, which is what lets a program that reads to the
    // end of the input stop instead of refusing once more.
    let src = format!(
        "{PRELUDE}fn flint_rt_read_line(): Option(string) {{}}\n\
         fn main(): unit {{\n\
         \x20 let Some(line) = flint_rt_read_line() else {{ say(\"none\"); return; }};\n\
         \x20 show(\"length\", flint_rt_str_len(line));\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run_fed("read_nothing", &src, b"");
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        vec!["none"],
        "{out}"
    );
}

#[test]
fn a_calculator_answers_a_well_formed_expression() {
    let (out, status) = run_example("calc_input", b"2 + 3 * 4\n");
    assert_eq!(status, 0, "{out}");
    // The example answers six lines, and a probe feeds one, so the first line
    // is the answer under test and the rest are the end of input.
    assert_eq!(out.lines().next(), Some("14"), "{out}");
    let (out, status) = run_example("calc_input", b"(2 + 3) * 4\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(out.lines().next(), Some("20"), "{out}");
    let (out, status) = run_example("calc_input", b"20 - 5 - 3\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(out.lines().next(), Some("12"), "{out}");
}

#[test]
fn a_calculator_refuses_a_byte_the_language_does_not_spell() {
    // The old parser dropped the byte and everything after it and answered 2.
    // Each probe is a byte string of its own length, because the type of the
    // slice is part of the type of the array.
    let probes: [(&str, &[u8], &str); 5] = [
        ("dollar", b"2 + $ 3\n", "an unrecognised byte"),
        ("question", b"2 ? 3\n", "an unrecognised operator"),
        ("tab", b"2 +\t3\n", "a tab between operands"),
        ("unclosed", b"(2 + 3\n", "an unclosed paren"),
        ("trailing", b"2 3\n", "a token the parse never reached"),
    ];
    for (name, input, note) in probes {
        let (out, _) = run_example("calc_input", input);
        // The first line is the probe, and it must be refused rather than
        // answered. The five lines after it are the end of input.
        assert!(out.contains("cannot parse"), "{note}: {out}");
        assert!(
            !out.lines()
                .next()
                .unwrap_or("")
                .chars()
                .all(|c| c.is_ascii_digit()),
            "{name}: {note} must not answer a number, and it answered {out}"
        );
    }
}

#[test]
fn a_calculator_refuses_the_expression_that_answered_correctly_by_accident() {
    // `2 + -5` used to answer -3. The answer was right and the parse was wrong:
    // the + lost its operand and the - was read as a binary minus. A right
    // answer from a wrong parse passes a test that checks only the answer.
    let (out, _) = run_example("calc_input", b"2 + -5\n");
    assert_eq!(
        out.lines().next(),
        Some("cannot parse at 4"),
        "a negative operand must be refused at the minus, and it answered {out}"
    );
}

#[test]
fn a_program_tells_an_empty_line_from_the_end_of_the_input() {
    // read_line answers an empty string for both, so a program that reads until
    // empty refuses once at the end and a program that wants to stop at the end
    // cannot. The answer is an option: Some of the line, or None at the end.
    let src = format!(
        "{PRELUDE}fn flint_rt_read_line(): Option(string) {{}}\n\
         fn read_all(i: int): int {{\n\
         \x20 let Some(line) = flint_rt_read_line() else {{ return i; }};\n\
         \x20 return read_all(i + 1);\n\
         }}\n\
         fn main(): unit {{\n\
         \x20 show(\"lines\", read_all(0));\n\
         }}\n\
         main();\n"
    );
    // Three lines, and the end of the input is not a fourth.
    let (out, status) = run_fed("read_to_end", &src, b"one\ntwo\nthree\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        vec!["lines=3"],
        "{out}"
    );
    // A blank line in the middle is a line, not the end.
    let (out, status) = run_fed("read_blank", &src, b"one\n\nthree\n");
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        vec!["lines=3"],
        "{out}"
    );
}

#[test]
fn a_block_put_replaces_one_element_and_leaves_the_block_it_was_given() {
    // The bug this retires: a program that replaces one element rebuilds the
    // block by walking it, and the walk needs a start index. Passing the index
    // that was searched for instead of the index the walk starts at drops the
    // prefix, silently, and answers a plausible number. It was written three
    // times before this existed. The runtime holds the index, so there is none
    // for a program to get wrong.
    let src = format!(
        "{PRELUDE}fn flint_rt_block_put(b: [int], at: int, v: int): [int] {{}}\n\
         fn main(): unit {{\n\
         \x20 let xs: [int] = [10, 20, 30];\n\
         \x20 let ys = flint_rt_block_put(xs, 1, 99);\n\
         \x20 show(\"len\", flint_rt_block_len(ys));\n\
         \x20 show(\"at_1\", ys[1]);\n\
         \x20 show(\"at_0\", ys[0]);\n\
         \x20 show(\"at_2\", ys[2]);\n\
         \x20 show(\"original_at_1\", xs[1]);\n\
         }}\n\
         main();\n"
    );
    let (out, status) = run("block_put", &src);
    assert_eq!(status, 0, "{out}");
    assert_eq!(
        out.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>(),
        vec!["len=3", "at_1=99", "at_0=10", "at_2=30", "original_at_1=20"],
        "{out}"
    );
}
