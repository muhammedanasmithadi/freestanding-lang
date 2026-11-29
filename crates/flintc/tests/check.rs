//! Integration tests for the `--check` flag of the driver.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp_file(name: &str, contents: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("flintc-check-tests-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join(name);
    fs::write(&path, contents).expect("write temp file");
    path
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_flintc"))
        .args(args)
        .output()
        .expect("run flintc")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn workspace_file(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

#[test]
fn the_sample_program_checks_with_nothing_to_report() {
    let path = workspace_file("examples/hello.fl");
    let output = run(&["--check", path.to_str().expect("a path")]);

    assert!(output.status.success(), "stderr: {}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "", "a clean file prints nothing");
}

#[test]
fn a_condition_that_is_not_a_bool_fails_with_its_code() {
    let path = temp_file("cond.fl", "let x = if 1 { 2 } else { 3 };\n");
    let output = run(&["--check", path.to_str().expect("a path")]);

    assert!(!output.status.success(), "the file must not check");
    let stdout = stdout_of(&output);
    assert!(stdout.contains("E_CONDITION_NOT_BOOL"), "stdout: {stdout}");
    assert!(stdout.contains(":1,12:"), "stdout: {stdout}");
    assert!(
        stdout.starts_with("E_CONDITION_NOT_BOOL "),
        "stdout: {stdout}"
    );
}

#[test]
fn a_cast_is_a_parse_failure_because_no_cast_exists() {
    let path = temp_file("cast.fl", "let x = 1 as int;\n");
    let output = run(&["--check", path.to_str().expect("a path")]);

    assert!(!output.status.success(), "the file must not compile");
    let stdout = stdout_of(&output);
    let stderr = stderr_of(&output);
    assert!(
        !stdout.contains("E_"),
        "a parse failure has no code: {stdout}"
    );
    assert!(stderr.contains("expected ';'"), "stderr: {stderr}");
    assert!(stderr.contains("found 'as'"), "stderr: {stderr}");
}

#[test]
fn without_the_flag_the_driver_still_prints_the_program() {
    let path = temp_file("print.fl", "let x = 1;\n");
    let output = run(&[path.to_str().expect("a path")]);

    assert!(output.status.success(), "stderr: {}", stderr_of(&output));
    assert_eq!(stdout_of(&output), "let x = 1;\n");
}

#[test]
fn one_diagnostic_per_line_and_one_exit_code() {
    let path = temp_file(
        "many.fl",
        "fn f(a: int): int { return a; }\nlet a = nope;\nlet b = f(true);\n",
    );
    let output = run(&["--check", path.to_str().expect("a path")]);

    assert!(!output.status.success(), "the file must not check");
    let stdout = stdout_of(&output);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "stdout: {stdout}");
    assert!(lines[0].starts_with("E_UNKNOWN_NAME "), "stdout: {stdout}");
    assert!(
        lines[1].starts_with("E_ARGUMENT_TYPE_MISMATCH "),
        "stdout: {stdout}"
    );
}

#[test]
fn the_flag_without_a_file_prints_the_usage() {
    let output = run(&["--check"]);

    assert!(!output.status.success(), "expected a failure");
    assert!(
        stdout_of(&output).contains("usage: flintc"),
        "stdout: {}",
        stdout_of(&output)
    );
}
