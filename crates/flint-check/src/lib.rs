//! The Flint type checker.
//!
//! The checker has no `any`, no cast, and no error type. A program that does
//! not check cannot be made to compile by asking more nicely, which is the
//! whole point of the stage.

pub mod checker;
pub mod errors;
pub mod runtime;
pub mod types;
pub mod volatile;

pub use checker::{check_program, check_program_for_type};
pub use errors::{Code, Diagnostic};
pub use types::{record, RecordField, Type};
