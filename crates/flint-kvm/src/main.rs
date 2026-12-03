//! The `flint-kvm` binary.
//!
//! It boots one guest image, prints every byte the image writes to the serial
//! port, and leaves with the status the image wrote to the exit port. A guest
//! that never writes that port reports a diagnostic on stderr and exits 124.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use flint_kvm as kvm;

/// What the command line holds.
struct Options {
    /// The image to boot.
    path: Option<PathBuf>,
    /// How long the guest may run, in milliseconds.
    deadline_ms: u64,
    /// The bytes already waiting on the guest's serial port.
    input: Vec<u8>,
}

const USAGE: &str = "usage: flint-kvm [--deadline MS] [--input PATH] <image.elf>\n\
      \n\
      The image is a freestanding ELF the Flint driver linked against the\n\
      x86_64-unknown-none runtime archive. Every byte the guest writes to the\n\
      serial port goes to stdout, and the byte it writes to port 0x501 becomes\n\
      this loader's exit status.\n\
      \n\
      The deadline is 2000 ms unless --deadline says otherwise.\n\
      \n\
      --input PATH reads bytes the guest will find waiting on its serial\n\
      port, which is how a program that reads gets something to read. Without\n\
      it a guest reads nothing, and a program that waits finishes with an empty\n\
      line rather than hanging.";

fn parse_args(args: &[String]) -> Options {
    let mut options = Options {
        path: None,
        deadline_ms: kvm::DEFAULT_DEADLINE_MS,
        input: Vec::new(),
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--deadline" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    if let Ok(milliseconds) = value.parse() {
                        options.deadline_ms = milliseconds;
                    }
                }
            }
            "--input" => {
                index += 1;
                if let Some(value) = args.get(index) {
                    match std::fs::read(value) {
                        Ok(bytes) => options.input = bytes,
                        Err(err) => {
                            eprintln!("flint-kvm: cannot read {value}: {err}");
                            std::process::exit(1);
                        }
                    }
                }
            }
            other => {
                if options.path.is_none() {
                    options.path = Some(PathBuf::from(other));
                }
            }
        }
        index += 1;
    }
    options
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let options = parse_args(&args);
    let Some(path) = options.path else {
        println!("{USAGE}");
        return ExitCode::from(2);
    };

    match kvm::run_image_fed(&path, options.deadline_ms, options.input) {
        Err(message) => {
            eprintln!("flint-kvm: {message}");
            ExitCode::FAILURE
        }
        Ok(run) => {
            // The bytes go out in the order the guest wrote them, so what this
            // loader prints is what the guest produced.
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            if lock
                .write_all(&run.bytes)
                .and_then(|()| lock.flush())
                .is_err()
            {
                return ExitCode::FAILURE;
            }
            drop(lock);
            if let Some(status) = run.status() {
                return ExitCode::from(status);
            }
            let note = run
                .note
                .unwrap_or_else(|| "the guest never wrote the exit port".to_string());
            eprintln!("flint-kvm: {note}");
            ExitCode::from(kvm::DEADLINE_EXIT_CODE)
        }
    }
}
