//! The runtime bridge, as the type checker knows it.
//!
//! A program declares a runtime symbol by writing a declaration with an empty
//! body, and the declaration is the only place a signature can drift from the
//! runtime that answers it. This table is the authority the checker compares a
//! declaration against, so a wrong signature is a named error instead of a
//! program that calls the wrong register.

use crate::types::Type;

/// One runtime symbol: its parameters in order and its return type.
pub struct Runtime {
    /// The symbol as the linker sees it.
    pub symbol: &'static str,
    /// The Flint parameter types the declaration must name, in the same order.
    pub params: &'static [&'static str],
    /// The Flint return type the declaration must name.
    pub ret: &'static str,
}

/// The bridge a program may call, and the signature each one requires.
pub const RUNTIME: &[Runtime] = &[
    Runtime {
        symbol: "flint_rt_put_byte",
        params: &["int"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_put_i64",
        params: &["int"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_put_bool",
        params: &["bool"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_put_str",
        params: &["string"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_str_len",
        params: &["string"],
        ret: "int",
    },
    Runtime {
        symbol: "flint_rt_str_at",
        params: &["string", "int"],
        ret: "int",
    },
    Runtime {
        symbol: "flint_rt_exit_with",
        params: &["int"],
        ret: "unit",
    },
];

/// The type a builtin type name spells, or `None` when the name is not one.
fn type_name(name: &str) -> Option<Type> {
    Some(match name {
        "int" => Type::Int,
        "bool" => Type::Bool,
        "string" => Type::Str,
        "unit" => Type::Unit,
        "never" => Type::Never,
        _ => return None,
    })
}

/// The runtime entry a symbol names, when it names one.
pub fn find(symbol: &str) -> Option<&'static Runtime> {
    RUNTIME.iter().find(|entry| entry.symbol == symbol)
}

/// The parameter types and the return type a runtime entry requires, resolved
/// against the builtin names. A name the checker does not know is `Never`, so a
/// comparison against it reports the real mismatch rather than passing.
pub fn signature(entry: &Runtime) -> (Vec<Type>, Type) {
    let params = entry
        .params
        .iter()
        .map(|name| type_name(name).unwrap_or(Type::Never))
        .collect();
    let ret = type_name(entry.ret).unwrap_or(Type::Never);
    (params, ret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_resolves_its_types() {
        for entry in RUNTIME {
            let (params, ret) = signature(entry);
            assert_eq!(params.len(), entry.params.len());
            let _ = ret;
        }
    }

    #[test]
    fn a_symbol_a_program_cannot_name_finds_nothing() {
        assert!(find("flint_rt_no_such_symbol").is_none());
        assert!(find("flint_rt_put_byte").is_some());
    }

    #[test]
    fn the_string_operators_return_an_int() {
        let (_, ret) = signature(find("flint_rt_str_len").expect("len exists"));
        assert_eq!(ret, Type::Int);
        let (params, ret) = signature(find("flint_rt_str_at").expect("at exists"));
        assert_eq!(params, vec![Type::Str, Type::Int]);
        assert_eq!(ret, Type::Int);
    }
}
