//! Integration tests for the code generator, driven through the driver.
//!
//! Every test runs `flintc` as a subprocess, because that is the surface a user
//! drives. The examples under `examples/codegen` each pair a program with a
//! `.expected` file holding the exact stdout bytes, so a change in the emitted
//! code shows up as a changed byte at the end of the pipeline rather than as a
//! changed line of assembly.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn flintc() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_flintc"));
    command.env("FLINT_ROOT", workspace_root());
    command
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the workspace root")
}

fn workspace_file(relative: &str) -> PathBuf {
    workspace_root().join(relative)
}

fn run(args: &[&Path]) -> Output {
    flintc().args(args).output().expect("run flintc")
}

fn stdout_of(output: &Output) -> Vec<u8> {
    output.stdout.clone()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

/// Every example program, in name order, so a failure names one program.
fn example_pairs() -> Vec<(PathBuf, PathBuf)> {
    let directory = workspace_file("examples/codegen");
    let mut names: Vec<String> = fs::read_dir(&directory)
        .expect("read the example directory")
        .map(|entry| entry.expect("read one entry").file_name())
        .filter(|name| name.to_string_lossy().ends_with(".fl"))
        .map(|name| name.to_string_lossy().trim_end_matches(".fl").to_string())
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let program = directory.join(format!("{name}.fl"));
            let expected = directory.join(format!("{name}.expected"));
            assert!(
                expected.exists(),
                "{name}.fl has no {name}.expected beside it"
            );
            (program, expected)
        })
        .collect()
}

/// The programs that stop the guest with a trap rather than a status.
const TRAP_EXAMPLES: [&str; 6] = [
    "division_by_zero",
    "remainder_by_zero",
    "overflow_add",
    "overflow_mul",
    "overflow_sub",
    "stack_overflow",
];

#[test]
fn every_example_builds_runs_and_matches_its_expected_bytes() -> std::io::Result<()> {
    let pairs = example_pairs();
    assert!(pairs.len() >= 15, "the gate wants at least 15 pairs");
    let work = temp_dir("flintc-codegen-examples");
    for (program, expected) in &pairs {
        let name = program
            .file_stem()
            .expect("a stem")
            .to_string_lossy()
            .to_string();
        let image = work.join(format!("{name}.elf"));
        let built = run(&[program.as_path(), Path::new("-o"), image.as_path()]);
        assert!(
            built.status.success(),
            "{name} does not build: {}",
            stderr_of(&built)
        );
        // An example with an input file is fed the same bytes the gate feeds
        // the guest, so a program that reads is checked rather than answered
        // with an empty line.
        let input = program.with_extension("input");
        let mut command = Command::new(&image);
        if input.exists() {
            command.stdin(Stdio::from(std::fs::File::open(&input)?));
        }
        let ran = command
            .output()
            .unwrap_or_else(|err| panic!("{name} cannot run: {err}"));
        let got = stdout_of(&ran);
        let want = fs::read(expected).expect("read the expected bytes");
        let status = ran.status.code().expect("a status");
        let want_status = if TRAP_EXAMPLES.contains(&name.as_str()) {
            134
        } else {
            0
        };
        assert_eq!(status, want_status, "{name} exits {want_status}");
        assert_eq!(
            got,
            want,
            "{name} prints the wrong bytes:\n got {:?}\nwant {:?}",
            String::from_utf8_lossy(&got),
            String::from_utf8_lossy(&want)
        );
    }
    let _ = fs::remove_dir_all(&work);
    Ok(())
}

#[test]
fn the_driver_runs_one_example_and_streams_its_stdout() {
    let program = workspace_file("examples/codegen/if_chain.fl");
    let expected = fs::read(workspace_file("examples/codegen/if_chain.expected"))
        .expect("read the expected bytes");
    let output = run(&[program.as_path(), Path::new("--run")]);
    assert!(
        output.status.success(),
        "the run failed: {}",
        stderr_of(&output)
    );
    assert_eq!(stdout_of(&output), expected);
}

#[test]
fn the_emit_flag_writes_the_same_bytes_twice() {
    let program = workspace_file("examples/codegen/records.fl");
    let work = temp_dir("flintc-codegen-emit");
    let first = work.join("first.s");
    let second = work.join("second.s");
    for path in [&first, &second] {
        let output = run(&[
            Path::new("--emit"),
            program.as_path(),
            Path::new("-o"),
            path.as_path(),
        ]);
        assert!(
            output.status.success(),
            "emit failed: {}",
            stderr_of(&output)
        );
    }
    assert_eq!(
        fs::read(&first).expect("read the first assembly"),
        fs::read(&second).expect("read the second assembly")
    );
    let text = String::from_utf8(fs::read(&first).expect("read the assembly")).expect("utf8");
    assert!(text.contains("flint_main:"), "{text}");
    assert!(!text.contains("/home/"), "the text carries a path: {text}");
    let _ = fs::remove_dir_all(&work);
}

#[test]
fn the_default_flag_still_prints_the_program_unchanged() {
    let program = workspace_file("examples/codegen/records.fl");
    let output = run(&[program.as_path()]);
    assert!(
        output.status.success(),
        "print failed: {}",
        stderr_of(&output)
    );
    let text = String::from_utf8(stdout_of(&output)).expect("utf8");
    // The default flag prints the program, so the print starts the way the
    // source starts. The source used to start with a declaration of a runtime
    // symbol, which the runtime table makes unnecessary, and an assertion that
    // named it broke when those declarations were stripped.
    let source = fs::read_to_string(&program).expect("read the source");
    let first = source
        .lines()
        .find(|line| !line.trim().is_empty())
        .expect("the source holds a line");
    assert!(text.starts_with(first.trim_start()), "{text}");
    assert!(text.contains("type Point = { x: int, y: int };"), "{text}");
}

#[test]
fn a_function_that_parks_a_left_operand_restores_the_register_on_every_exit() {
    // A left operand that is not a leaf waits in a register instead of a word
    // of the frame, which halves the words a comparison and an addition move.
    // The register is callee-saved, so a function that uses it saves it at its
    // entry, and the prologue that saves it is one instruction at the top of
    // the function rather than one per park: a `return` written before the
    // operation that parks still has to give the register back. `list.fl`
    // builds a tree whose left branch returns before the right branch parks,
    // and it walked off the end of its own frame when the exit did not restore
    // it.
    let path = temp_source(
        "park.fl",
        "fn f(n: int, s: string): int {\n\
         \x20   if (n > 0) {\n\
         \x20       return 0;\n\
         \x20   };\n\
         \x20   for i in 0..1 {\n\
         \x20       let x = flint_rt_str_len(s) + flint_rt_str_len(s);\n\
         \x20       let y = flint_rt_str_len(s) + flint_rt_str_len(s);\n\
         \x20   };\n\
         \x20   return 5;\n\
         }\n\
         fn main(): unit {\n\
         \x20   flint_rt_put_i64(f(1, \"abcd\"));\n\
         \x20   flint_rt_put_i64(f(0, \"abcd\"));\n\
         }\n\
         main();\n",
    );
    let work = temp_dir("flintc-codegen-park");
    let assembly = work.join("park.s");
    let output = run(&[
        path.as_path(),
        Path::new("--emit"),
        Path::new("-o"),
        assembly.as_path(),
    ]);
    assert!(
        output.status.success(),
        "emit failed: {}",
        stderr_of(&output)
    );
    let text = fs::read_to_string(&assembly).expect("read the assembly");
    let body = function_text(&text, "f");

    // The register is saved once, and every exit of the function reads it back.
    let saves = count_of(&body, "pushq %r15");
    let restores = count_of(&body, "popq %r15");
    let returns = count_of(&body, "ret");
    assert_eq!(saves, 1, "one save at the entry of `f`: {body}");
    assert_eq!(
        restores, returns,
        "every exit of `f` restores the register it saved: {body}"
    );

    // The operation reads the register it parked the left operand in, so the
    // frame does not hold a copy of either operand.
    let parked = body.lines().filter(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("movq ") && trimmed.trim_end().ends_with(", %r15")
    }).count();
    assert_eq!(parked, 2, "two parks in `f`: {body}");
    assert!(
        body.lines().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("addq ") && trimmed.trim_end().ends_with(", %r15")
        }),
        "the additions run in place on the parked word: {body}"
    );
    assert!(
        !body.contains("movq %r15, 0(%rsp)"),
        "the parked word is not copied back into the frame: {body}"
    );

    // The exit that follows a park and the exit that runs before one both give
    // back the same number of bytes, because the prologue reserved them once.
    let reserved = number_after(&body, "subq $").expect("the frame of `f`");
    for line in body.lines() {
        if let Some(given) = number_after(line, "addq $") {
            assert_eq!(
                given, reserved,
                "an exit gives back a frame of a different size: {body}"
            );
        }
    }

    // And the answers are the ones the source asks for: minus one where the
    // branch is taken, and one past the length where it is not.
    let image = work.join("park.elf");
    let output = run(&[
        path.as_path(),
        Path::new("-o"),
        image.as_path(),
    ]);
    assert!(
        output.status.success(),
        "build failed: {}",
        stderr_of(&output)
    );
    let ran = Command::new(&image).output().expect("run the image");
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "05",
        "the parked left operand is not the one the addition answers with"
    );
}

/// The lines of one function in an emitted file: from its label to the label of
/// the next one, or to the section that follows.
fn function_text(assembly: &str, name: &str) -> String {
    let start = assembly
        .find(&format!("\n{name}:\n"))
        .unwrap_or_else(|| panic!("no `{name}` in the assembly"));
    let after = &assembly[start + 1..];
    let end = after
        .find("\n    .globl ")
        .unwrap_or_else(|| panic!("no function follows `{name}`"));
    after[..end].to_string()
}

/// How many lines of a body start with one instruction, whitespace trimmed.
fn count_of(body: &str, instruction: &str) -> usize {
    body.lines()
        .filter(|line| line.trim_start() == instruction)
        .count()
}

/// The number an instruction's operand names, where the operand is one.
fn number_after(line: &str, prefix: &str) -> Option<i64> {
    let at = line.find(prefix)? + prefix.len();
    let digits: String = line[at..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[test]
fn seven_parameters_are_refused_with_their_code_and_nothing_on_stdout() {
    let path = temp_source(
        "seven.fl",
        "fn f(a: int, b: int, c: int, d: int, e: int, f: int, g: int): int { return 1; }\nlet x = f(1, 2, 3, 4, 5, 6, 7);\n",
    );
    let work = temp_dir("flintc-codegen-seven");
    let image = work.join("seven.elf");
    let output = run(&[path.as_path(), Path::new("-o"), image.as_path()]);
    assert!(!output.status.success(), "seven parameters must be refused");
    assert!(stdout_of(&output).is_empty(), "stdout holds something");
    assert!(
        stderr_of(&output).contains("E_CODEGEN_TOO_MANY_PARAMETERS"),
        "stderr: {}",
        stderr_of(&output)
    );
    assert!(!image.exists(), "an image was written anyway");
}

#[test]
fn equality_on_two_records_is_answered_not_refused() {
    // Records compare field by field and strings compare byte for byte, so the
    // one aggregate with no honest comparison is the option, which no program
    // builds yet. Until one can, this asserts the record case answers.
    let path = temp_source(
        "recordeq.fl",
        "type P = { x: int, y: int };\nlet a: P = { x: 1, y: 2 };\nlet b: P = { x: 1, y: 2 };\nlet c = a == b;\n",
    );
    let work = temp_dir("flintc-codegen-eq");
    let image = work.join("eq.elf");
    let output = run(&[path.as_path(), Path::new("-o"), image.as_path()]);
    assert!(output.status.success(), "the record comparison must build");
}

#[test]
fn a_local_and_a_parameter_do_not_share_a_frame_word() {
    // A comparison holds its left side in a register. When it held a second
    // frame word instead, that word landed on a parameter, so a function with
    // a record parameter, a local, and a comparison of two strings read the
    // field from the wrong place and ran off the record.
    let path = temp_source(
        "collide.fl",
"fn flint_rt_put_byte(b: int): unit {}\nfn flint_rt_put_str(s: string): unit {}\nfn nl(): unit { flint_rt_put_byte(10); }\ntype Card = { one: string, two: string };\nfn show(c: Card, key: string): unit {\n  let same = c.one == key;\n  let other = c.two == key;\n  if same { flint_rt_put_str(c.one); nl(); }; if other { flint_rt_put_str(c.two); nl(); }; }\nlet c: Card = { one: \"first\", two: \"second\" };\nshow(c, \"second\");\n"
    );
    let output = run(&[&path, Path::new("--run")]);
    assert!(
        output.status.success(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&stdout_of(&output)), "second\n");
}

#[test]
fn a_file_that_does_not_check_is_refused_before_any_assembly_is_written() {
    let path = temp_source("bad.fl", "let x = 1\nlet y = 2;\n");
    let work = temp_dir("flintc-codegen-check");
    let image = work.join("bad.elf");
    let output = run(&[path.as_path(), Path::new("-o"), image.as_path()]);
    assert!(
        !output.status.success(),
        "a file that does not check is refused"
    );
    // A file that does not parse reports the parse failure on stderr, exactly
    // as the driver reports one without an output path.
    assert!(
        stderr_of(&output).contains("expected ';'"),
        "stderr: {}",
        stderr_of(&output)
    );
    assert!(
        stdout_of(&output).is_empty(),
        "stdout: {:?}",
        stdout_of(&output)
    );
    assert!(!image.exists(), "an image was written anyway");
    let assembly = work.join("bad.s");
    assert!(!assembly.exists(), "assembly was written anyway");
}

#[test]
fn an_empty_body_that_names_no_bridge_is_a_codegen_error() {
    let path = temp_source("nobridge.fl", "fn nothing(v: int): unit {}\nnothing(1);\n");
    let work = temp_dir("flintc-codegen-bridge");
    let image = work.join("bridge.elf");
    let output = run(&[path.as_path(), Path::new("-o"), image.as_path()]);
    assert!(
        !output.status.success(),
        "an unknown bridge must be refused"
    );
    assert!(
        stderr_of(&output).contains("E_CODEGEN_UNKNOWN_BRIDGE"),
        "stderr: {}",
        stderr_of(&output)
    );
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{}-{}", name, std::process::id()));
    fs::create_dir_all(&dir).expect("create the temp dir");
    dir
}

fn temp_source(name: &str, contents: &str) -> PathBuf {
    let dir = temp_dir("flintc-codegen-source");
    let path = dir.join(name);
    fs::write(&path, contents).expect("write the temp source");
    path
}
