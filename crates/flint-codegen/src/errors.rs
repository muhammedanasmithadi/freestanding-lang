//! Code generator failures.
//!
//! Each carries a stable `E_CODEGEN_*` name, one sentence, and the position of
//! the tree node that cannot be lowered. The name is what tests and editors
//! match on, so it changes only when the rule behind it changes.

use std::fmt;

use flint_lexer::Pos;

/// Why a checked tree cannot become machine code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodegenCode {
    /// More than six parameters, so the register calling convention runs out.
    TooManyParameters,
    /// More than six arguments at one call site.
    TooManyArguments,
    /// `==` or `!=` on two aggregates, which would compare addresses.
    EqualityOnAggregate,
    /// A record field type that names no known alias.
    RecordAliasUnresolved,
    /// A type annotation that names no builtin and no alias.
    UnknownTypeName,
    /// A field the record layout does not hold.
    UnknownRecordField,
    /// A name no binding introduces.
    UnknownName,
    /// An empty-bodied declaration that names no runtime bridge symbol.
    UnknownBridge,
    /// A keyed block whose element names no `key` field to read a key from.
    KeyedBlockNeedsAKey,
}

impl CodegenCode {
    /// The stable machine-readable name of this code.
    pub fn name(self) -> &'static str {
        match self {
            CodegenCode::TooManyParameters => "E_CODEGEN_TOO_MANY_PARAMETERS",
            CodegenCode::TooManyArguments => "E_CODEGEN_TOO_MANY_ARGUMENTS",
            CodegenCode::EqualityOnAggregate => "E_CODEGEN_EQUALITY_ON_AGGREGATE",
            CodegenCode::RecordAliasUnresolved => "E_CODEGEN_RECORD_ALIAS_UNRESOLVED",
            CodegenCode::UnknownTypeName => "E_CODEGEN_UNKNOWN_TYPE_NAME",
            CodegenCode::UnknownRecordField => "E_CODEGEN_UNKNOWN_RECORD_FIELD",
            CodegenCode::UnknownName => "E_CODEGEN_UNKNOWN_NAME",
            CodegenCode::UnknownBridge => "E_CODEGEN_UNKNOWN_BRIDGE",
            CodegenCode::KeyedBlockNeedsAKey => "E_CODEGEN_KEYED_BLOCK_NEEDS_A_KEY",
        }
    }
}

/// One failure to lower a tree, with the position that caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError {
    pub code: CodegenCode,
    pub pos: Pos,
    pub message: String,
}

impl CodegenError {
    /// Build one failure.
    pub fn new(code: CodegenCode, pos: Pos, message: impl Into<String>) -> Self {
        Self {
            code,
            pos,
            message: message.into(),
        }
    }
}

impl fmt::Display for CodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.code.name(), self.pos, self.message)
    }
}

impl std::error::Error for CodegenError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_a_stable_name() {
        let codes = [
            CodegenCode::TooManyParameters,
            CodegenCode::TooManyArguments,
            CodegenCode::EqualityOnAggregate,
            CodegenCode::RecordAliasUnresolved,
            CodegenCode::UnknownTypeName,
            CodegenCode::UnknownRecordField,
            CodegenCode::UnknownName,
            CodegenCode::UnknownBridge,
        ];
        for code in codes {
            assert!(
                code.name().starts_with("E_CODEGEN_"),
                "{code:?} has no stable name"
            );
        }
    }

    #[test]
    fn an_error_prints_its_code_position_and_sentence() {
        let err = CodegenError::new(
            CodegenCode::TooManyParameters,
            Pos::new(3, 3, 12),
            "`f` takes 7 parameters, and six registers carry them",
        );
        assert_eq!(
            err.to_string(),
            "E_CODEGEN_TOO_MANY_PARAMETERS line 3, column 12: `f` takes 7 parameters, and six registers carry them"
        );
    }
}
