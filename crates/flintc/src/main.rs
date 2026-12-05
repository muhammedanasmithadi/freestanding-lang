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

use flint_check::types::Type;
use flint_check::{check_program, check_program_for_type, Diagnostic};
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
    /// Read lines from stdin, answer each one, and keep the declarations.
    Repl,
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
    // The string this returns is a whole line, because a diagnostic from a `use`
    // names the file that wrote the `use` and not the file the driver was given,
    // and a caller that prefixes the root again would name a path twice.
    let program = parse_source(&source).map_err(|err| format!("{}: {err}", path.display()))?;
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
            "--repl" => {
                options.mode = Mode::Repl;
                options.path = None;
            }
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
    // A session reads lines and builds nothing beside itself, so no output path
    // or run flag turns it into a build.
    if matches!(
        options.mode,
        Mode::Check | Mode::Emit | Mode::Format | Mode::FormatCheck | Mode::Repl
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

/// The runtime a session compiles with.
///
/// A session's file lives beside the process rather than beside a workspace, so a
/// `use` cannot name a library beside it. These are the declarations the runtime
/// table already carries, written out once.
const REPL_PRELUDE: &str = "\
fn flint_rt_put_byte(b: int): unit {}\n\
fn flint_rt_put_i64(v: int): unit {}\n\
fn flint_rt_put_bool(v: bool): unit {}\n\
fn flint_rt_put_str(s: string): unit {}\n\
fn flint_rt_text_of_f(v: float): string {}\n\
fn nl(): unit { flint_rt_put_byte(10); }\n\
";

/// Read lines from stdin, answer each, and keep everything declared so far.
///
/// The language has no mutable state, so a session is not a process that grows.
/// It is a program that grows: every declaration a line makes is kept, and the
/// next line is checked against the program those declarations spell. A bare
/// expression is answered by compiling the whole program so far with one main
/// that prints that expression's value, which means the answer is always the one
/// the compiler itself would give.
fn repl() -> ExitCode {
    use std::io::{BufRead, IsTerminal, Write};
    // A line's own declarations, which the session keeps between lines.
    let mut declared = String::new();
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    println!("flint. :quit to leave.");
    // A prompt is written only for a person, because a session whose input is a
    // file answers one clean line per input line.
    let interactive = std::io::stdin().is_terminal();
    loop {
        if interactive {
            print!("flint> ");
            let _ = std::io::stdout().flush();
        }
        let Some(Ok(line)) = lines.next() else {
            // An end of input is the same as leaving.
            return ExitCode::SUCCESS;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == ":quit" || trimmed == ":q" {
            return ExitCode::SUCCESS;
        }
        // A declaration is kept and answers nothing, because the program is what
        // keeps it.
        if is_declaration(trimmed) {
            declared.push_str(trimmed);
            declared.push(10 as char);
            continue;
        }
        let answer = answer_line(&declared, trimmed);
        match answer {
            Ok(text) => {
                print!("{text}");
                let _ = std::io::stdout().flush();
            }
            Err(message) => {
                println!("{message}");
                let _ = std::io::stdout().flush();
            }
        }
    }
}

/// Whether a line declares something rather than answering a value.
fn is_declaration(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    matches!(
        first,
        "let" | "type" | "fn" | "use" | "assert" | "for" | "return"
    )
}

/// Compile the program the session has so far, with one main that prints a
/// value, and answer with what the program printed.
fn answer_line(declared: &str, line: &str) -> Result<String, String> {
    // The expression is bound to a name, because that is how the checker answers
    // with a type and how the printer knows what to call.
    let candidate = format!("{declared}let __repl_value = {line};");
    let program = parse_source(&candidate).map_err(|err| err.to_string())?;
    let ty = check_program_for_type(&program, "__repl_value")
        .map_err(|diags| report_inline(&diags, declared.lines().count()))?;

    // The printer for a value of one type, which is the runtime call that spells
    // it. A unit answers nothing, and a value the language has no spell for
    // answers with its type instead of a lie.
    // A value of each type is spelled by the call that prints it. A unit answers
    // nothing, and a value the language has no spell for answers with its type
    // rather than a lie about what it is.
    let print = match ty {
        Type::Int => "flint_rt_put_i64(__repl_value);",
        Type::Bool => "flint_rt_put_i64(if __repl_value { 1; } else { 0; });",
        Type::Str => "flint_rt_put_str(__repl_value);",
        Type::Float => "flint_rt_put_str(flint_rt_text_of_f(__repl_value));",
        Type::Unit => "",
        other => return Ok(format!("{other}\n")),
    };
    // The binding lives inside main, because a function body may not read a
    // top-level one, and the value is the one the line names.
    let program_text = format!(
        "{REPL_PRELUDE}{declared}fn main(): unit {{ let __repl_value = {line}; {print} nl(); }}\nmain();\n"
    );
    let program = parse_source(&program_text).map_err(|err| err.to_string())?;
    let diagnostics = check_program(&program);
    if !diagnostics.is_empty() {
        return Err(report_inline(&diagnostics, declared.lines().count()));
    }
    // The program is written to a file, because every stage below reads one, and
    // a session's own file is beside the workspace it was started from.
    // The session's file lives beside the workspace, because every stage below
    // finds the runtime archive from the source's own directory.
    let root = workspace_root().ok_or_else(|| {
        "no workspace holds the runtime archive, so a session cannot answer".to_string()
    })?;
    // A session of its own: an atomic counter, because one process can hold more
    // than one session at a time and two sessions that shared a file would answer
    // with each other's program.
    static SESSIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let session = SESSIONS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = root
        .join("target")
        .join(format!("flint-repl-{}-{session}", std::process::id()));
    let source = dir.join("repl.fl");
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    std::fs::write(&source, &program_text)
        .map_err(|err| format!("cannot write {}: {err}", source.display()))?;
    let assembly = assembly_of(&source)?;
    let assembly_path = dir.join("repl.s");
    std::fs::write(&assembly_path, &assembly)
        .map_err(|err| format!("cannot write {}: {err}", assembly_path.display()))?;
    let image = dir.join("repl.elf");
    if let Err(message) = build_image(&assembly_path, &image, &source) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(message);
    }
    // The image streams its own stdout, so it is captured rather than inherited,
    // because a session answers one line at a time.
    let output = Command::new(&image)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("cannot run {}: {err}", image.display()))?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// A diagnostic list as one line, because a session reads one line back.
/// A diagnostic list as one line, counted against the line that was typed.
///
/// The candidate program is everything the session has so far plus the line, so
/// a position in it is the line's own position once the declarations before it
/// are subtracted.
fn report_inline(diags: &[Diagnostic], declared_lines: usize) -> String {
    diags
        .iter()
        .map(|diag| {
            format!(
                "{} at {}:{}: {}",
                diag.code,
                diag.pos.line.saturating_sub(declared_lines as u32),
                diag.pos.col,
                diag.msg
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The bytes of stack the compiler's walks get.
///
/// The parser, the checker, and the printer all recurse over the tree they are
/// handed, and a left-deep expression like a thousand additions is one tree.
/// The default stack carries about six hundred of those frames before the
/// runtime aborts the process with no diagnostic, which is the one outcome the
/// language promises never to produce. A thread of its own carries the walk
/// instead.
const COMPILER_STACK_BYTES: usize = 512 * 1024 * 1024;

fn main() -> ExitCode {
    // A thread with room to recurse, so a deep program is answered rather than
    // crashing the compiler. The exit code travels back through the join.
    let worker = std::thread::Builder::new()
        .stack_size(COMPILER_STACK_BYTES)
        .spawn(run)
        .expect("a thread of this size starts");
    match worker.join() {
        Ok(code) => code,
        Err(_) => {
            // A panic in the walk is still a failure the caller can see.
            ExitCode::from(1)
        }
    }
}

/// The whole command, from the arguments it was given to the status it answers.
fn run() -> ExitCode {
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
    if matches!(options.mode, Mode::Repl) {
        return repl();
    }
    let Some(path) = options.path else {
        return usage_exit();
    };

    match options.mode {
        // A session was answered before any of this ran, because it has no file
        // to read. The arm holds the shape so the match stays exhaustive.
        Mode::Repl => ExitCode::SUCCESS,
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
                // read_program returns a whole line: it carries its own path,
                // because a diagnostic from a `use` is about the file that wrote
                // it and not about the file the driver was given.
                //
                // It is printed on standard error with a parse failure, and a
                // checker diagnostic goes to standard output while a codegen
                // error goes to standard error. The split is what the project
                // already had and is stated in SPEC.md rather than unified here:
                // a caller reads both, and a gate that reads one misses half the
                // refusals.
                eprintln!("{message}");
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
                    // A whole line from read_program, which carries its own path,
                    // and printed on standard error with the others the run
                    // path already put there, for the reason the Check arm
                    // gives.
                    eprintln!("{message}");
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
                    // the driver's descriptors. The child inherits stdin too,
                    // because a program reads what it was given, and a session
                    // that nulls it is a different path below.
                    let status = Command::new(&output).status();
                    // A plain `--run` wrote its image into the temporary
                    // directory, and nothing ever took it out again: one image,
                    // its assembly, and its object file per invocation, forever.
                    // A gate that runs a hundred programs a minute filled
                    // /tmp with nearly two hundred thousand files and then
                    // failed to write one more, which reads as a disk fault and
                    // is a compiler that does not sweep up after itself.
                    //
                    // The sweep names the three files and not the directory
                    // holding them. The parent of a temporary image is the
                    // temporary directory itself, so a `remove_dir_all` of it
                    // empties /tmp, which is a far larger thing than a compiler
                    // was ever asked to do. A run with an output path beside the
                    // source is not swept either, because a directory a program
                    // named is not the driver's to remove.
                    if options.run && output.starts_with(std::env::temp_dir()) {
                        for suffix in ["s", "o", "elf"] {
                            let stale = output.with_extension(suffix);
                            let _ = fs::remove_file(stale);
                        }
                    }
                    match status {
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
