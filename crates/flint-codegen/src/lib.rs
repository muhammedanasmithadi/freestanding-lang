//! The x86-64 code generator.
//!
//! One machine word holds every Flint value. `emit` walks a checked tree and
//! writes GNU assembler text, with no timestamps and no paths in the output, so
//! two runs over the same source produce identical bytes. The driver assembles
//! that text and links it against `flint-rt`.

pub mod emit;
pub mod errors;
pub mod layout;

pub use errors::{CodegenCode, CodegenError};
pub use layout::{RecordLayout, RECORD_ALIGN, WORD};

use flint_syntax::Program;

/// Lower a whole program to assembly text.
pub fn emit_program(program: &Program) -> Result<String, Vec<CodegenError>> {
    emit::emit(program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flint_syntax::parse_source;

    #[test]
    fn the_entry_point_is_emitted_once() {
        let program = parse_source("let x = 1;\n").expect("it parses");
        let text = emit_program(&program).expect("it emits");
        assert_eq!(text.matches("flint_main:").count(), 1, "{text}");
    }

    #[test]
    fn the_output_carries_no_path_and_no_timestamp() {
        let program = parse_source("let x = 1;\n").expect("it parses");
        let text = emit_program(&program).expect("it emits");
        assert!(!text.contains("/home/"), "{text}");
        assert!(!text.contains("File:"), "{text}");
    }

    #[test]
    fn every_failure_names_a_code() {
        let program = parse_source("fn f(a: int): unit {}\n").expect("it parses");
        let errors = emit_program(&program).expect_err("no such bridge");
        assert!(errors[0].code.name().starts_with("E_CODEGEN_"));
    }
}
