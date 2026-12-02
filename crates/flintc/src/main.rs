//! The Flint compiler driver.
//!
//! Without a flag the driver parses a file and prints it back as canonical
//! source. With `--check` it parses, type checks, and prints one line per
//! diagnostic. With `--emit` it writes the assembly the code generator
//! produces. With an output path it assembles and links that text into a
//! freestanding image against the runtime archive, and `--run` executes it.
//! Every later stage plugs in behind the same command line, so the driver
//! stays stable while the pipeline grows.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use flint_check::{check_program, Diagnostic};
use flint_codegen::{emit_program, CodegenError};
use flint_syntax::{parse_source, print_program};

const USAGE: &str = "usage: flintc [--check | --emit] <file.fl> [-o output] [--run]\n\
     \n\
     The driver parses the file and prints it back as canonical source.\n\
     With --check it type checks the file and prints one line per diagnostic,\n\
     then exits 1 when the file does not check.\n\
     With --emit it writes the x86-64 assembly the generator produces, and with\n\
     an output path it assembles and links that text against the runtime, then\n\
     exits 1 when the generator refuses the tree.\n\
     With --run it builds the image and executes it, streaming its stdout.\n\
     \n\
     Each diagnostic reads `E_CODE path:line,column: message`.";

/// What the driver does with one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Parse, print, and write the canonical source back over the file.
    Format,
    /// Parse, print, and report whether the file already reads canonically.
    FormatCheck,
    /// Parse and print the canonical source back.
    Print,
    /// Parse, check, and report every diagnostic.
    Check,
    /// Parse, check, and write the assembly.
    Emit,
    /// Parse, check, emit, assemble, and link an image.
    Build,
}

/// The parsed command line.
struct Options {
    mode: Mode,
    path: Option<PathBuf>,
    output: Option<PathBuf>,
    run: bool,
}

/// The program a file names, with every \ replaced by the file it names.
///
/// The expansion happens here, before anything checks or emits, so a program
/// that uses a library is one flat tree by the time a type is resolved. The
/// canonical printer prints the file as it was written, with its uses, so the
/// two see different shapes on purpose.
fn read_program(path: &Path) -> Result<flint_syntax::Program, String> {
    let source =
        fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let program = parse_source(&source).map_err(|err| err.to_string())?;
    flint_syntax::resolve_uses(&program, path).map_err(|err| err.to_string())
}

/// Write the canonical source back over a file.
///
/// The printer is the language's own, so a formatted file is the one the compiler
/// would print and reparse, and a program that rounds-trips through it once is
/// stable after that.
fn format_source(path: &Path) -> Result<(), String> {
    let source =
        fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let program = parse_source(&source).map_err(|err| err.to_string())?;
    let printed = print_program(&program);
    if printed == source {
        return Ok(());
    }
    fs::write(path, printed).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

/// Report whether a file already reads canonically, without writing anything.
fn format_check(path: &Path) -> Result<(), String> {
    let source =
        fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let program = parse_source(&source).map_err(|err| err.to_string())?;
    if print_program(&program) == source {
        return Ok(());
    }
    Err(format!("{} is not canonical", path.display()))
}

fn print_source(path: &Path) -> Result<(), String> {
    // The canonical print shows the file as it was written, with its uses, so
    // a round trip through the printer reproduces the "use" it started from.
    let source =
        fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let program = parse_source(&source).map_err(|err| err.to_string())?;
    print!("{}", print_program(&program));
    Ok(())
}

fn report(path: &Path, diagnostics: &[Diagnostic]) {
    for diag in diagnostics {
        println!(
            "{} {}:{},{}: {}",
            diag.code,
            path.display(),
            diag.pos.line,
            diag.pos.col,
            diag.msg
        );
    }
}

/// Report one codegen failure. The code goes to stderr, and nothing reaches
/// stdout, because a program that does not lower produces no output.
fn report_codegen(path: &Path, errors: &[CodegenError]) {
    for err in errors {
        eprintln!(
            "{} {}:{},{}: {}",
            err.code.name(),
            path.display(),
            err.pos.line,
            err.pos.col,
            err.message
        );
    }
}

fn usage_exit() -> ExitCode {
    println!("{USAGE}");
    ExitCode::from(2)
}

/// Read the command line. The first flag decides the mode, and every later
/// flag stays where the earlier stages put it.
fn parse_args(args: &[String]) -> Options {
    let mut options = Options {
        mode: Mode::Print,
        path: None,
        output: None,
        run: false,
    };
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        match arg.as_str() {
            "--help" | "-h" => {
                options.mode = Mode::Print;
                options.path = None;
                return options;
            }
            "--check" => options.mode = Mode::Check,
            "--emit" => options.mode = Mode::Emit,
            "--format" => options.mode = Mode::Format,
            "--fmt-check" => options.mode = Mode::FormatCheck,
            "--run" => {
                options.run = true;
                options.mode = Mode::Build;
            }
            "-o" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    options.output = Some(PathBuf::from(value));
                    if options.mode == Mode::Print {
                        options.mode = Mode::Build;
                    }
                }
            }
            _ => {
                if options.path.is_none() {
                    options.path = Some(PathBuf::from(arg));
                }
            }
        }
        index += 1;
    }
    // A formatting mode is not a build, and no output path or run flag turns it
    // into one.
    if matches!(
        options.mode,
        Mode::Check | Mode::Emit | Mode::Format | Mode::FormatCheck
    ) {
        return options;
    }
    match (&options.output, options.run) {
        (None, false) => options,
        _ => {
            options.mode = Mode::Build;
            options
        }
    }
}

/// The workspace root, found by walking up from the working directory.
fn workspace_root() -> Option<PathBuf> {
    workspace_root_from(None)
}

/// The workspace root, found from the directory given, else from the directory
/// the program was called in, else from the binary. A program that names a file
/// inside the workspace works no matter which directory it is called from.
fn workspace_root_from(start: Option<&Path>) -> Option<PathBuf> {
    if let Ok(root) = std::env::var("FLINT_ROOT") {
        return Some(PathBuf::from(root));
    }
    let mut dir = match start {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir().ok()?,
    };
    loop {
        if dir
            .join("crates")
            .join("flint-rt")
            .join("Cargo.toml")
            .exists()
        {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// The workspace root that holds a source file.
fn workspace_for(source: &Path) -> Option<PathBuf> {
    let start = std::fs::canonicalize(source)
        .ok()
        .and_then(|path| path.parent().map(|parent| parent.to_path_buf()));
    workspace_root_from(start.as_deref())
}

/// The archive inside a workspace the generated code links against.
fn runtime_archive_in(root: &Path) -> PathBuf {
    if let Ok(target) = std::env::var("FLINT_TARGET") {
        return PathBuf::from(target).join("release").join("libflint_rt.a");
    }
    root.join("target").join("release").join("libflint_rt.a")
}

/// Build the runtime archive every time, because a stale one links against
/// symbols that no longer exist and the failure arrives as a linker message.
/// Cargo makes the rebuild incremental, so a run that changed nothing is quick.
/// True when the archive is newer than every file it was built from, so the
/// spawn that checks can be skipped.
///
/// The archive is a release build of the runtime crate, so the files that can
/// change it are its manifest and its sources. A file newer than the archive
/// means the archive may be stale, and then cargo runs.
fn archive_is_current(archive: &Path, root: &Path) -> bool {
    let Ok(archive_time) = archive.metadata().and_then(|meta| meta.modified()) else {
        return false;
    };
    let runtime = root.join("crates").join("flint-rt");
    let mut sources = vec![runtime.join("Cargo.toml")];
    let Ok(entries) = fs::read_dir(runtime.join("src")) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "rs") {
            sources.push(path);
        }
    }
    sources.iter().all(|path| {
        path.metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|time| time <= archive_time)
    })
}

fn build_archive(archive: &Path, root: &Path) -> Result<(), String> {
    let root = root.to_path_buf();
    // A current archive needs no spawn at all. The spawn costs about forty
    // milliseconds even when cargo decides nothing changed, and every program
    // run pays it.
    if archive.exists() && archive_is_current(archive, &root) {
        return Ok(());
    }
    let status = Command::new("cargo")
        .arg("build")
        .arg("--quiet")
        .arg("-p")
        .arg("flint-rt")
        .arg("--release")
        .arg("--no-default-features")
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|err| format!("cannot run cargo: {err}"))?;
    if !status.success() {
        return Err(format!(
            "cargo cannot build the runtime archive, so {} cannot be linked",
            archive.display()
        ));
    }
    if !archive.exists() {
        return Err(format!(
            "cargo built the runtime, but {} is not there",
            archive.display()
        ));
    }
    Ok(())
}

/// A throwaway path for an image a `--run` build makes and nothing keeps.
fn temp_image() -> PathBuf {
    let mut dir = std::env::temp_dir();
    let name = format!("flintc-run-{}-{:x}.elf", process_id(), counter());
    dir.push(name);
    dir
}

fn process_id() -> u32 {
    std::process::id()
}

/// A number no other image of this process uses.
fn counter() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    COUNT.fetch_add(1, Ordering::Relaxed)
}

/// The assembly path beside an output image.
fn assembly_path(output: &Path) -> PathBuf {
    output.with_extension("s")
}

/// Assemble the generator's text and link it against the runtime.
fn build_image(assembly: &Path, output: &Path, source: &Path) -> Result<(), String> {
    let root = workspace_for(source)
        .or_else(workspace_root)
        .ok_or_else(|| {
            "no workspace holds the runtime archive, so nothing can be linked".to_string()
        })?;
    let archive = runtime_archive_in(&root);
    build_archive(&archive, &root)?;
    let object = output.with_extension("o");
    let assemble = Command::new("as")
        .arg(assembly)
        .arg("-o")
        .arg(&object)
        .output()
        .map_err(|err| format!("cannot run as: {err}"))?;
    if !assemble.status.success() {
        return Err(format!(
            "as cannot assemble {}: {}",
            assembly.display(),
            String::from_utf8_lossy(&assemble.stderr).trim()
        ));
    }
    let ld = Command::new("ld")
        .arg("-e")
        .arg("_start")
        .arg("-o")
        .arg(output)
        .arg(&object)
        .arg(&archive)
        .output()
        .map_err(|err| format!("cannot run ld: {err}"))?;
    if !ld.status.success() {
        return Err(format!(
            "ld cannot link {}: {}",
            output.display(),
            String::from_utf8_lossy(&ld.stderr).trim()
        ));
    }
    set_executable(output);
    Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(metadata) = fs::metadata(path) {
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o755);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) {}

/// The assembly text of a checked program, or the reason it does not lower.
fn assembly_of(path: &Path) -> Result<String, String> {
    let program = read_program(path)?;
    let diagnostics = check_program(&program);
    if !diagnostics.is_empty() {
        report(path, &diagnostics);
        return Err(String::new());
    }
    match emit_program(&program) {
        Ok(text) => Ok(text),
        Err(errors) => {
            report_codegen(path, &errors);
            Err(String::new())
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        println!("{USAGE}");
        return ExitCode::from(2);
    }
    if args[0] == "--help" || args[0] == "-h" {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = parse_args(&args);
    let Some(path) = options.path else {
        return usage_exit();
    };

    match options.mode {
        Mode::Format => match format_source(&path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("{message}");
                ExitCode::FAILURE
            }
        },
        Mode::FormatCheck => match format_check(&path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("{message}");
                ExitCode::FAILURE
            }
        },
        Mode::Print => match print_source(&path) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("{}: {message}", path.display());
                ExitCode::FAILURE
            }
        },
        Mode::Check => match read_program(&path) {
            Ok(program) => {
                let diagnostics = check_program(&program);
                report(&path, &diagnostics);
                if diagnostics.is_empty() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(message) => {
                eprintln!("{}: {message}", path.display());
                ExitCode::FAILURE
            }
        },
        Mode::Emit | Mode::Build => {
            let output = options.output.clone().unwrap_or_else(|| {
                match options.run {
                    // A plain `--run` leaves nothing beside the source, so the
                    // image lands in a temporary directory.
                    true => temp_image(),
                    false => path.with_extension(""),
                }
            });
            match assembly_of(&path) {
                Err(message) if message.is_empty() => ExitCode::FAILURE,
                Err(message) => {
                    eprintln!("{}: {message}", path.display());
                    ExitCode::FAILURE
                }
                Ok(text) => {
                    let assembly = assembly_path(&output);
                    if let Err(err) = fs::create_dir_all(assembly.parent().unwrap_or(&output)) {
                        eprintln!("{}: {err}", path.display());
                        return ExitCode::FAILURE;
                    }
                    if let Err(err) = fs::write(&assembly, &text) {
                        eprintln!(
                            "{}: cannot write {}: {err}",
                            path.display(),
                            assembly.display()
                        );
                        return ExitCode::FAILURE;
                    }
                    if options.mode == Mode::Emit {
                        return ExitCode::SUCCESS;
                    }
                    if let Err(err) = build_image(&assembly, &output, &path) {
                        eprintln!("{}: {err}", path.display());
                        return ExitCode::FAILURE;
                    }
                    if !options.run {
                        return ExitCode::SUCCESS;
                    }
                    // The image streams its own stdout, so the child inherits
                    // the driver's descriptors.
                    match Command::new(&output).stdin(Stdio::null()).status() {
                        Ok(status) => match status.code() {
                            Some(code) => ExitCode::from(code as u8),
                            None => ExitCode::FAILURE,
                        },
                        Err(err) => {
                            eprintln!("{}: cannot run {}: {err}", path.display(), output.display());
                            ExitCode::FAILURE
                        }
                    }
                }
            }
        }
    }
}
