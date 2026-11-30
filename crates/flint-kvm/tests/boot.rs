//! One real image boots, and the bytes the guest prints are the assertion.
//!
//! Every test here goes through the library surface, builds a guest ELF with
//! the driver, and boots it. A test that asserts on an internal shape proves
//! nothing about the boot, so the assertions name the bytes, the status, and the
//! reason the boot ended.

use std::path::{Path, PathBuf};
use std::process::Command;

use flint_kvm::run_image;

/// Where the workspace root is.
///
/// The crate sits in a member directory, so the root is found by walking up to
/// the manifest that declares the workspace rather than by counting levels.
fn workspace() -> PathBuf {
    let mut at = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    loop {
        let manifest = at.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                return at;
            }
        }
        let Some(parent) = at.parent() else {
            panic!("no workspace root above {}", env!("CARGO_MANIFEST_DIR"));
        };
        at = parent.to_path_buf();
    }
}

/// Build a guest ELF from a Flint source file through the driver.
///
/// The build runs the same pipeline the user runs, so the image under test is
/// the image a command produces.
fn guest_image(source: &Path, name: &str) -> PathBuf {
    let assembly = std::env::temp_dir().join(format!("flint-boot-{name}.s"));
    let object = std::env::temp_dir().join(format!("flint-boot-{name}.o"));
    let image = std::env::temp_dir().join(format!("flint-boot-{name}.elf"));

    let status = Command::new(driver())
        .arg("--emit")
        .arg(source)
        .arg("-o")
        .arg(&assembly)
        .output()
        .expect("the driver runs");
    assert!(
        status.status.success(),
        "the driver refused {}: {}",
        source.display(),
        String::from_utf8_lossy(&status.stderr)
    );

    let status = Command::new("as")
        .arg("--64")
        .arg(&assembly)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("the assembler runs");
    assert!(status.status.success(), "the assembler failed");

    let archive = workspace().join("target/x86_64-unknown-none/release/libflint_rt.a");
    let status = Command::new("ld")
        .arg("-e")
        .arg("_start")
        .arg("--static")
        .arg("-o")
        .arg(&image)
        .arg(&object)
        .arg(&archive)
        .output()
        .expect("the linker runs");
    assert!(status.status.success(), "the linker failed");
    image
}

/// Build the driver the test drives.
fn ensure_driver() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let built = Command::new(cargo)
        .arg("build")
        .arg("-p")
        .arg("flintc")
        .current_dir(workspace())
        .status()
        .expect("cargo runs");
    assert!(built.success(), "the driver must build");
}

/// The driver binary, built into the workspace target directory.
fn driver() -> PathBuf {
    let candidate = workspace().join("target/debug/flintc");
    assert!(
        candidate.exists(),
        "the driver must be built before the boot test runs"
    );
    candidate
}

/// Build the runtime archive the guest image links against.
fn ensure_runtime_archive() {
    let built = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()))
        .arg("build")
        .arg("-p")
        .arg("flint-rt")
        .arg("--target")
        .arg("x86_64-unknown-none")
        .arg("--profile")
        .arg("release")
        .arg("--no-default-features")
        .current_dir(workspace())
        .status()
        .expect("cargo runs");
    assert!(built.success(), "the runtime archive must build");
}

/// Boot one example and return the bytes and the status the guest left.
fn boot(source: &Path, name: &str) -> (Vec<u8>, Option<u8>) {
    ensure_runtime_archive();
    ensure_driver();
    let image = guest_image(source, name);
    let run = run_image(&image, 5000).expect("the image boots");
    let bytes = run.bytes.clone();
    (bytes, run.status())
}

#[test]
fn a_flint_program_runs_with_no_operating_system() {
    let (bytes, status) = boot(
        &workspace().join("examples/codegen/if_chain.fl"),
        "if_chain",
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        "negative\nzero\npositive\n"
    );
    assert_eq!(status, Some(0));
}

#[test]
fn the_guest_prints_the_same_bytes_the_host_build_prints() {
    let source = workspace().join("examples/codegen/arithmetic.fl");
    let expected = std::fs::read(workspace().join("examples/codegen/arithmetic.expected"))
        .expect("the expected file is there");
    let (bytes, status) = boot(&source, "arithmetic");
    assert_eq!(bytes, expected);
    assert_eq!(status, Some(0));
}

#[test]
fn an_overflow_trap_reports_over_the_serial_port() {
    let (bytes, status) = boot(
        &workspace().join("examples/codegen/overflow_add.fl"),
        "overflow_add",
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        "before=1\nflint: integer overflow\n"
    );
    // 134 is the conventional status for an abort, and the trap picks it.
    assert_eq!(status, Some(134));
}

#[test]
fn a_program_that_runs_out_of_stack_reports_it() {
    let (bytes, status) = boot(
        &workspace().join("examples/codegen/stack_overflow.fl"),
        "stack_overflow",
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        "flint: the stack is exhausted\n"
    );
    assert_eq!(status, Some(134));
}

#[test]
fn division_by_zero_reports_over_the_serial_port() {
    let (bytes, status) = boot(
        &workspace().join("examples/codegen/division_by_zero.fl"),
        "division_by_zero",
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        "before=1\nflint: division by zero\n"
    );
    assert_eq!(status, Some(134));
}

#[test]
fn a_string_literal_keeps_every_byte_including_the_escape() {
    // The assembler reads escape sequences in its string directives, so a
    // literal backslash survives only when the emitter doubles it.
    let (bytes, status) = boot(
        &workspace().join("examples/codegen/string_literal.fl"),
        "string_literal",
    );
    assert!(
        String::from_utf8_lossy(&bytes).contains("and a \\ backslash"),
        "the backslash must survive the assembler: {:?}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(status, Some(0));
}
