//! The Flint type system.
//!
//! Every value has exactly one of these types. There is no `any`, no
//! `unknown`, and no error type, so the checker has no hole to fall back on
//! when it does not understand a program.

use std::fmt;
use std::sync::{Arc, OnceLock};

/// A concrete Flint type.
#[derive(Clone)]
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
    /// A block under construction, with a length that grows and a capacity it
    /// grows into. One owner holds it at a time, and a freeze turns it into an
    /// ordinary block. It is not a value a program can store: no return type,
    /// no record field, and no block element is one.
    Transient(Box<Type>),
    /// A word of device state, at an address the compiler approved. It is not a
    /// value a program holds: a read is a load the program cannot know the answer
    /// to in advance, and a write is a store it cannot read back, so the name is
    /// the only place a program may hold one. No return type, no record field,
    /// and no block element is one.
    Volatile,
    /// An exact record. Two record types are equal when they name the same
    /// fields with the same types, in any order.
    Record(Vec<RecordField>),
    /// A function type: the parameter types, then the return type.
    Fn(Vec<Type>, Box<Type>),
    /// A record type a `type` declaration named, and the body it declared.
    ///
    /// A declaration that refers to itself cannot be unfolded: unfolding one
    /// never finishes, and unfolding it a fixed number of times makes two
    /// spellings of one type land on different shapes, which is how a list
    /// used to be refused. The name is what a program writes, and the body is
    /// what the declaration said, joined to itself at every self-reference so
    /// a walk can go as deep as the program likes. Every position that names
    /// the declaration holds this same value, so a parameter, a field, and a
    /// return type all agree without being unfolded.
    Alias {
        name: String,
        body: Arc<AliasBody>,
    },
}

/// The body of a declaration, filled in after the declaration is built.
///
/// A recursive declaration cannot be built in one step, because its body holds
/// the declaration and the declaration holds its body. The body starts empty
/// while the shape is assembled and is filled once the shape is complete, so
/// the type is finite to build and a walk through it goes as deep as the
/// program goes and no further.
#[derive(Default)]
pub struct AliasBody(OnceLock<Type>);

impl AliasBody {
    fn filled(&self) -> &Type {
        self.0.get().unwrap_or(&UNFILLED)
    }
}

/// The body an unfilled declaration answers with. Every declaration is filled
/// before anyone asks, so this exists to keep the answer a reference rather
/// than a temporary.
static UNFILLED: Type = Type::Never;

/// One field of a record type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordField {
    pub name: String,
    pub ty: Type,
}

/// Two types are equal by the rule each pair of shapes carries.
///
/// The arms are spelled out rather than derived, because an `Alias` is equal
/// to another `Alias` when the two name the same declaration and nothing else.
/// A derived comparison would walk a body that holds itself, and it would never
/// finish.
impl PartialEq for Type {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Type::Alias { name: a, .. }, Type::Alias { name: b, .. }) => a == b,
            (Type::Option(a), Type::Option(b)) => a == b,
            (Type::Array(a), Type::Array(b)) => a == b,
            (Type::Transient(a), Type::Transient(b)) => a == b,
            // A register is the same register or it is not a register at all.
            // Without this arm two names for one register compared unequal,
            // which made the accumulator's own element type refuse itself.
            (Type::Volatile, Type::Volatile) => true,
            (Type::Fn(params_a, ret_a), Type::Fn(params_b, ret_b)) => {
                params_a == params_b && ret_a == ret_b
            }
            (Type::Record(a), Type::Record(b)) => a == b,
            (Type::Int, Type::Int)
            | (Type::Float, Type::Float)
            | (Type::Bool, Type::Bool)
            | (Type::Str, Type::Str)
            | (Type::Unit, Type::Unit)
            | (Type::Never, Type::Never) => true,
            _ => false,
        }
    }
}

impl Eq for Type {}

/// The debug form follows the display form, because a debug print of a
/// recursive type would otherwise walk a body that holds itself.
impl fmt::Debug for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

/// The type a declaration's body becomes once every self-reference in it is
/// replaced by the declaration itself.
///
/// `shape` is the body as it was written, with each self-reference still a
/// placeholder. The answer holds a reference back to itself in place of each
/// one, so the type is finite to build and infinite to walk, which is exactly
/// what a recursive declaration is.
pub fn alias(name: &str, shape: Type) -> Type {
    // A declaration that does not refer to itself is its shape. A program that
    // spells the fields out inline and one that names the declaration keep
    // answering wherever either is required, which is how they always behaved.
    // Only a declaration that refers to itself needs a name of its own, because
    // only that one cannot be unfolded.
    if !refers_to_self(&shape, name) {
        return shape;
    }
    let body = Arc::new(AliasBody::default());
    // Every self-reference in the shape becomes the declaration itself, so the
    // body is finite to store and a walk through it never runs out.
    let filled = replace_named(
        &shape,
        name,
        &Type::Alias {
            name: name.to_string(),
            body: body.clone(),
        },
    );
    let _ = body.0.set(filled);
    Type::Alias {
        name: name.to_string(),
        body,
    }
}

/// Whether a shape names a declaration inside itself.
///
/// The walk stops at a declaration it meets, because a declaration already
/// carries its own body and descending into one would walk a cycle. A
/// self-reference sits at the top of some position in the shape, so not
/// descending finds every one of them.
fn refers_to_self(ty: &Type, name: &str) -> bool {
    match ty {
        Type::Alias { name: open, .. } => open == name,
        Type::Array(inner) | Type::Option(inner) | Type::Transient(inner) => {
            refers_to_self(inner, name)
        }
        Type::Fn(params, ret) => {
            params.iter().any(|param| refers_to_self(param, name)) || refers_to_self(ret, name)
        }
        Type::Record(fields) => fields.iter().any(|field| refers_to_self(&field.ty, name)),
        _ => false,
    }
}

/// The type with every placeholder for `name` replaced by `replacement`.
///
/// A placeholder is recognised by its name and not by its body, because the
/// body of a placeholder is never read.
fn replace_named(ty: &Type, name: &str, replacement: &Type) -> Type {
    match ty {
        Type::Alias { name: open, .. } if open == name => replacement.clone(),
        Type::Array(inner) => Type::Array(Box::new(replace_named(inner, name, replacement))),
        Type::Option(inner) => Type::Option(Box::new(replace_named(inner, name, replacement))),
        Type::Transient(inner) => {
            Type::Transient(Box::new(replace_named(inner, name, replacement)))
        }
        Type::Fn(params, ret) => Type::function(
            params
                .iter()
                .map(|param| replace_named(param, name, replacement))
                .collect(),
            replace_named(ret, name, replacement),
        ),
        Type::Record(fields) => record(
            fields
                .iter()
                .map(|field| RecordField {
                    name: field.name.clone(),
                    ty: replace_named(&field.ty, name, replacement),
                })
                .collect(),
        ),
        other => other.clone(),
    }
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

    /// The body a declaration named, for a reader that wants its fields.
    ///
    /// One level is enough. A declaration that refers to itself holds its own
    /// name again at the position the program has not reached yet, and that
    /// position is unwrapped when the program does reach it, so the walk goes
    /// as deep as the program goes and no further.
    pub fn unaliased(&self) -> &Type {
        match self {
            Type::Alias { body, .. } => body.filled(),
            other => other,
        }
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
        // A declaration stands for what it names, so a value of a named type
        // answers wherever that type or its shape is required. The unwrapping
        // happens only when exactly one side names a declaration: two names are
        // compared as names, which is what stops a recursive type from being
        // walked for as long as the program keeps walking it. A declaration
        // deeper inside a shape is reached one level at a time, so a block of
        // cells and a block of blocks of cells each reach theirs when the
        // program reaches that position.
        let (from, to) = match (from, to) {
            (Type::Alias { .. }, Type::Alias { .. }) => (from, to),
            (Type::Alias { .. }, _) => (from.unaliased(), to),
            (_, Type::Alias { .. }) => (from, to.unaliased()),
            pair => pair,
        };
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
            (Type::Array(a), Type::Array(b)) => Self::assignable(a, b),
            (Type::Option(a), Type::Option(b)) => Self::assignable(a, b),
            // An accumulator is one owner's, and its element type is the
            // boundary. No `never` wildcard travels here, unlike a block's,
            // because a callee whose parameter is `transient(int)` must not
            // be handed an accumulator whose elements are strings, and a
            // block's wildcard exists for words the runtime moves without
            // reading rather than for values it hands on.
            (Type::Transient(a), Type::Transient(b)) => a == b,
            // A register is the same register or it is not a register at all,
            // so the two are equal or the position is refused.
            (Type::Volatile, Type::Volatile) => true,
            (Type::Fn(params_a, ret_a), Type::Fn(params_b, ret_b)) => {
                params_a.len() == params_b.len()
                    && params_a
                        .iter()
                        .zip(params_b)
                        .all(|(x, y)| Self::assignable(x, y))
                    && Self::assignable(ret_a, ret_b)
            }
            // Two records match when every field of one names a field of the
            // other with a type that fits, which is the same rule the field
            // diagnostic reports with.
            (Type::Record(a), Type::Record(b)) => {
                a.len() == b.len()
                    && a.iter().all(|f| {
                        b.iter()
                            .any(|g| g.name == f.name && Self::assignable(&f.ty, &g.ty))
                    })
            }
            _ => from == to,
        }
    }

    /// The fields of a record type, or nothing for every other type. A
    /// declaration that names a record answers with the fields it declared.
    pub fn fields(&self) -> Option<&[RecordField]> {
        match self {
            Type::Record(fields) => Some(fields),
            Type::Alias { body, .. } => body.filled().fields(),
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
            Type::Transient(inner) => write!(f, "transient({inner})"),
            Type::Volatile => write!(f, "volatile"),
            // A diagnostic that names an alias prints the name the program
            // wrote, so the message can be copied back into the source.
            Type::Alias { name, .. } => write!(f, "{name}"),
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

/// True when `ty` is `[float]`, an array of floats whose elements can be
/// processed with SSE packed instructions.
pub fn is_float_array(ty: &Type) -> bool {
    matches!(ty.unaliased(), Type::Array(inner) if matches!(**inner, Type::Float))
}
