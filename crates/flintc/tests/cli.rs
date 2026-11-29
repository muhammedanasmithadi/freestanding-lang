use std::fs;
use std::process::Command;

fn temp_file(name: &str, contents: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("flintc-tests-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    let path = dir.join(name);
    fs::write(&path, contents).expect("write temp file");
    path
}

#[test]
fn prints_a_valid_program() {
    let path = temp_file(
        "valid.fl",
        "type Point = { x: int, y: int };\nfn area(p: Point): int { return p.x * p.y; }\nlet p = { x: 2, y: 3 };\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_flintc"))
        .arg(&path)
        .output()
        .expect("run flintc");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout,
        "type Point = { x: int, y: int };\nfn area(p: Point): int {\n    return p.x * p.y;\n}\nlet p = { x: 2, y: 3 };\n"
    );
}

#[test]
fn fails_with_a_position_on_a_bad_program() {
    let path = temp_file("bad.fl", "let x = 1\nlet y = 2;\n");
    let output = Command::new(env!("CARGO_BIN_EXE_flintc"))
        .arg(&path)
        .output()
        .expect("run flintc");

    assert!(!output.status.success(), "expected a failure");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("line 2, column 1"), "stderr: {stderr}");
    assert!(stderr.contains("expected ';'"), "stderr: {stderr}");
}

#[test]
fn fails_on_a_missing_file() {
    let output = Command::new(env!("CARGO_BIN_EXE_flintc"))
        .arg("/nonexistent/file.fl")
        .output()
        .expect("run flintc");

    assert!(!output.status.success(), "expected a failure");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot read"), "stderr: {stderr}");
}
