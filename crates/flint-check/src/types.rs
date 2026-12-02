//! The Flint type system.
//!
//! Every value has exactly one of these types. There is no `any`, no
//! `unknown`, and no error type, so the checker has no hole to fall back on
//! when it does not understand a program.

use std::fmt;

/// A concrete Flint type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int,
    /// A finite floating-point number. Zero has one sign, and a value that
    /// does not exist traps rather than answering.
    Float,
    Bool,
    Str,
    Unit,
    /// The bottom type. An unreachable branch and a subexpression that failed
    /// to check both have it.
    Never,
    /// A value that is either present or absent. No null exists in the
    /// language, so nothing else can stand for absence.
    Option(Box<Type>),
    /// A fixed block of values in the arena, with a length the reader checks.
    /// Every value is one word, so every element is eight bytes wide.
    Array(Box<Type>),
    /// An exact record. Two record types are equal when they name the same
    /// fields with the same types, in any order.
    Record(Vec<RecordField>),
    /// A function type: the parameter types, then the return type.
    Fn(Vec<Type>, Box<Type>),
}

/// One field of a record type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordField {
    pub name: String,
    pub ty: Type,
}

/// Build a record type with its fields sorted by name. Sorting at
/// construction is what makes record equality ignore the order the fields were
/// written in.
pub fn record(mut fields: Vec<RecordField>) -> Type {
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    Type::Record(fields)
}

impl Type {
    /// Build an option type.
    pub fn option(inner: Type) -> Type {
        Type::Option(Box::new(inner))
    }

    /// A function type.
    pub fn function(params: Vec<Type>, ret: Type) -> Type {
        Type::Fn(params, Box::new(ret))
    }

    /// True when a value of type `from` can appear where `to` is required.
    ///
    /// `Never` flows in both directions. An expression that already failed to
    /// check must not produce a second diagnostic where its value is used, and
    /// a value of any type may be discarded into unreachable code. A declaration
    /// of a runtime symbol spells `never` for a parameter the runtime moves
    /// without reading, which is the same rule; a *return* statement is checked
    /// separately, because that is where the rule would let a program lie about
    /// a value's type.
    pub fn assignable(from: &Type, to: &Type) -> bool {
        match (from, to) {
            (Type::Never, _) | (_, Type::Never) => true,
            // A block whose element type is `never` is a block whose elements
            // nothing reads, so the type converts both ways. An operation that
            // carries a block without looking inside it -- a count, an insert,
            // a walk -- answers with one, and a program that built a block of a
            // known type wants it back with that type. The trust is the same in
            // both directions: the runtime moved words, and the program says
            // what those words hold.
            (Type::Array(a), Type::Array(b))
                if matches!(**a, Type::Never) || matches!(**b, Type::Never) =>
            {
                true
            }
            _ => from == to,
        }
    }

    /// The fields of a record type, or nothing for every other type.
    pub fn fields(&self) -> Option<&[RecordField]> {
        match self {
            Type::Record(fields) => Some(fields),
            _ => None,
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Float => write!(f, "float"),
            Type::Int => write!(f, "int"),
            Type::Bool => write!(f, "bool"),
            Type::Str => write!(f, "string"),
            Type::Unit => write!(f, "unit"),
            Type::Never => write!(f, "never"),
            // The spelling matches the syntax, so a diagnostic that names the
            // type can be copied back into a program.
            Type::Option(inner) => write!(f, "Option({inner})"),
            Type::Array(inner) => write!(f, "[{inner}]"),
            Type::Record(fields) => {
                // An empty record prints as `{}`, so the spaces belong to the
                // field list rather than to the braces.
                if fields.is_empty() {
                    return write!(f, "{{}}");
                }
                write!(f, "{{ ")?;
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}: {}", field.name, field.ty)?;
                }
                write!(f, " }}")
            }
            Type::Fn(params, ret) => {
                write!(f, "(")?;
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{param}")?;
                }
                write!(f, ") => {ret}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, ty: Type) -> RecordField {
        RecordField {
            name: name.to_string(),
            ty,
        }
    }

    #[test]
    fn record_equality_ignores_field_order() {
        let one = record(vec![field("x", Type::Int), field("y", Type::Bool)]);
        let other = record(vec![field("y", Type::Bool), field("x", Type::Int)]);
        assert_eq!(one, other);
        assert!(Type::assignable(&one, &other));
    }

    #[test]
    fn a_record_does_not_equal_a_record_with_an_extra_field() {
        let narrow = record(vec![field("x", Type::Int)]);
        let wide = record(vec![field("x", Type::Int), field("y", Type::Int)]);
        assert!(!Type::assignable(&narrow, &wide));
        assert!(!Type::assignable(&wide, &narrow));
    }

    #[test]
    fn never_flows_outward_and_nothing_flows_into_it() {
        // The value of no type is accepted everywhere, which is what stops a
        // cascade of diagnostics from one bad name.
        assert!(Type::assignable(&Type::Never, &Type::Int));
        // A declaration of a runtime symbol spells never for a parameter the
        // runtime moves without reading, which is the same rule.
        assert!(Type::assignable(&Type::Str, &Type::Never));
        assert!(!Type::assignable(&Type::Int, &Type::Str));
    }

    #[test]
    fn function_types_compare_exactly() {
        let one = Type::function(vec![Type::Int], Type::Int);
        let other = Type::function(vec![Type::Str], Type::Int);
        assert!(!Type::assignable(&one, &other));
        assert!(Type::assignable(
            &one,
            &Type::function(vec![Type::Int], Type::Int)
        ));
    }

    #[test]
    fn prints_every_type_in_source_shape() {
        assert_eq!(Type::Int.to_string(), "int");
        assert_eq!(Type::Bool.to_string(), "bool");
        assert_eq!(Type::Str.to_string(), "string");
        assert_eq!(Type::Unit.to_string(), "unit");
        assert_eq!(Type::Never.to_string(), "never");
        assert_eq!(Type::option(Type::Int).to_string(), "Option(int)");
        assert_eq!(
            record(vec![field("y", Type::Bool), field("x", Type::Int)]).to_string(),
            "{ x: int, y: bool }"
        );
        assert_eq!(record(Vec::new()).to_string(), "{}");
        assert_eq!(
            Type::function(vec![Type::Int, Type::Bool], Type::Str).to_string(),
            "(int, bool) => string"
        );
    }
}
