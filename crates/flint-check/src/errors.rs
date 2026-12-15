//! Type checker diagnostics.
//!
//! Each diagnostic carries a stable code, one sentence, and the position of the
//! tree node that failed. The code is what tests and editors match on, so its
//! name never changes once it ships.

use std::fmt;

use flint_lexer::Pos;

/// The reason a program failed to check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// A name that no `let`, parameter, or function declaration introduced.
    UnknownName,
    /// A second `let` for a name that is already bound in the same scope.
    DuplicateLet,
    /// A type annotation naming a type that does not exist.
    UnknownTypeName,
    /// A declaration of a function the program itself defines spells `never` or
    /// a block of `never`, which is the shape a runtime table uses for a
    /// parameter it moves without reading.
    WildcardInUserSignature,
    /// A `use` written somewhere other than the top level. The expansion runs
    /// before anything checks and reads the top level only, so such a use is
    /// legal as a statement and inert as an import: the program runs with no
    /// error and without the names it asked for.
    UseNotAtTopLevel,
    /// A condition that is not a bool.
    ConditionNotBool,
    /// The operand of `!` is not a bool.
    NotOperandNotBool,
    /// An operand of `+ - * / %` or unary `-` is not an int.
    ArithmeticOperandNotInt,
    /// An operand of `< <= > >=` is not an int.
    ComparisonOperandNotInt,
    /// The two sides of `==` or `!=` do not have the same type.
    EqualityOperandMismatch,
    /// A field value does not have the type the record type declares.
    RecordFieldMismatch,
    /// An index applied to a value that is not an array.
    IndexNotOnArray,
    /// An index that is not an int.
    IndexNotAnInt,
    /// Two elements of one array literal with different types.
    ArrayElementTypeMismatch,
    /// A match that does not have one absent arm and one present arm.
    MatchArmsMismatch,
    /// A field the record type does not declare.
    RecordExtraField,
    /// A field the record type declares and the literal leaves out.
    RecordMissingField,
    /// The same field name twice in one record literal or record type.
    DuplicateRecordField,
    /// Field access on a value that is not a record.
    FieldAccessNotRecord,
    /// A field the record type does not declare.
    UnknownField,
    /// A call whose callee is not a function.
    CallNotFunction,
    /// A call with the wrong number of arguments.
    ArgumentCountMismatch,
    /// An argument whose type is not the parameter type.
    ArgumentTypeMismatch,
    /// A returned value, or a body, whose type is not the annotated type.
    ReturnTypeMismatch,
    /// A `let` whose initializer type is not the annotated type.
    AnnotationMismatch,
    /// A declaration of a runtime symbol whose signature is not the one the
    /// runtime answers.
    RuntimeSignatureMismatch,
    /// The two branches of an `if` have different types.
    BranchTypeMismatch,
    /// An accumulator read twice, which is two owners for one block under
    /// construction. Only the call that pushes or freezes it may read it.
    TransientAliased,
    /// An accumulator read after it was handed on by a push or a freeze. The
    /// cell it named is spent, so the read has nothing behind it.
    TransientConsumed,
    /// An accumulator where a program cannot hold one: a function's return
    /// type, a record's field, or a block's element. The one-owner rule cannot
    /// hold across those, so the type is refused where it would travel.
    TransientNotStorable,
    /// A device register named at an address the compiler did not approve. The
    /// list is the whole way a program reaches hardware, so an address outside
    /// it is refused rather than dereferenced.
    VolatileAddressUnapproved,
    /// A device register compared or ordered. Two reads of one register are two
    /// moments rather than two values, so a comparison answers a number that
    /// changes under the program.
    VolatileCompared,
    /// A device register where a program cannot hold one: a function's return
    /// type, a record's field, or a block's element. The register is the
    /// device's, and a stored copy is a second name for state nobody can say.
    VolatileNotStorable,
}

impl Code {
    /// The stable machine-readable name of this code.
    pub fn name(self) -> &'static str {
        match self {
            Code::UnknownName => "E_UNKNOWN_NAME",
            Code::DuplicateLet => "E_DUPLICATE_LET",
            Code::UnknownTypeName => "E_UNKNOWN_TYPE_NAME",
            Code::WildcardInUserSignature => "E_WILDCARD_IN_USER_SIGNATURE",
            Code::UseNotAtTopLevel => "E_USE_NOT_AT_TOP_LEVEL",
            Code::ConditionNotBool => "E_CONDITION_NOT_BOOL",
            Code::NotOperandNotBool => "E_NOT_OPERAND_NOT_BOOL",
            Code::ArithmeticOperandNotInt => "E_ARITHMETIC_OPERAND_NOT_INT",
            Code::ComparisonOperandNotInt => "E_COMPARISON_OPERAND_NOT_INT",
            Code::EqualityOperandMismatch => "E_EQUALITY_OPERAND_MISMATCH",
            Code::RecordFieldMismatch => "E_RECORD_FIELD_MISMATCH",
            Code::RecordExtraField => "E_RECORD_EXTRA_FIELD",
            Code::RecordMissingField => "E_RECORD_MISSING_FIELD",
            Code::DuplicateRecordField => "E_DUPLICATE_RECORD_FIELD",
            Code::FieldAccessNotRecord => "E_FIELD_ACCESS_NOT_RECORD",
            Code::UnknownField => "E_UNKNOWN_FIELD",
            Code::CallNotFunction => "E_CALL_NOT_FUNCTION",
            Code::ArgumentCountMismatch => "E_ARGUMENT_COUNT_MISMATCH",
            Code::ArgumentTypeMismatch => "E_ARGUMENT_TYPE_MISMATCH",
            Code::ReturnTypeMismatch => "E_RETURN_TYPE_MISMATCH",
            Code::AnnotationMismatch => "E_ANNOTATION_MISMATCH",
            Code::RuntimeSignatureMismatch => "E_RUNTIME_SIGNATURE_MISMATCH",
            Code::BranchTypeMismatch => "E_BRANCH_TYPE_MISMATCH",
            Code::IndexNotOnArray => "E_INDEX_NOT_ON_ARRAY",
            Code::IndexNotAnInt => "E_INDEX_NOT_AN_INT",
            Code::ArrayElementTypeMismatch => "E_ARRAY_ELEMENT_TYPE_MISMATCH",
            Code::MatchArmsMismatch => "E_MATCH_ARMS_MISMATCH",
            Code::TransientAliased => "E_TRANSIENT_ALIASED",
            Code::TransientConsumed => "E_TRANSIENT_CONSUMED",
            Code::TransientNotStorable => "E_TRANSIENT_NOT_STORABLE",
            Code::VolatileAddressUnapproved => "E_VOLATILE_ADDRESS",
            Code::VolatileCompared => "E_VOLATILE_COMPARED",
            Code::VolatileNotStorable => "E_VOLATILE_NOT_STORABLE",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name())
    }
}

/// One failure to check, with the position that caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    pub msg: String,
    pub pos: Pos,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.code, self.pos, self.msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_CODES: &[Code] = &[
        Code::UnknownName,
        Code::DuplicateLet,
        Code::UnknownTypeName,
        Code::WildcardInUserSignature,
        Code::UseNotAtTopLevel,
        Code::ConditionNotBool,
        Code::NotOperandNotBool,
        Code::ArithmeticOperandNotInt,
        Code::ComparisonOperandNotInt,
        Code::EqualityOperandMismatch,
        Code::RecordFieldMismatch,
        Code::RecordExtraField,
        Code::RecordMissingField,
        Code::DuplicateRecordField,
        Code::FieldAccessNotRecord,
        Code::UnknownField,
        Code::CallNotFunction,
        Code::ArgumentCountMismatch,
        Code::ArgumentTypeMismatch,
        Code::ReturnTypeMismatch,
        Code::AnnotationMismatch,
        Code::RuntimeSignatureMismatch,
        Code::BranchTypeMismatch,
        Code::IndexNotOnArray,
        Code::IndexNotAnInt,
        Code::ArrayElementTypeMismatch,
        Code::MatchArmsMismatch,
        Code::TransientAliased,
        Code::TransientConsumed,
        Code::TransientNotStorable,
        Code::VolatileAddressUnapproved,
        Code::VolatileCompared,
        Code::VolatileNotStorable,
    ];

    #[test]
    fn every_code_name_is_stable_and_prefixed() {
        for code in ALL_CODES {
            assert!(
                code.name().starts_with("E_"),
                "{} has no prefix",
                code.name()
            );
            assert_eq!(code.to_string(), code.name());
        }
    }

    #[test]
    fn every_code_name_is_distinct() {
        let mut names: Vec<&str> = ALL_CODES.iter().map(|code| code.name()).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count, "two codes share a name");
    }
}
