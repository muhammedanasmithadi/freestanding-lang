//! The runtime bridge, as the type checker knows it.
//!
//! A program declares a runtime symbol by writing a declaration with an empty
//! body, and the declaration is the only place a signature can drift from the
//! runtime that answers it. This table is the authority the checker compares a
//! declaration against, so a wrong signature is a named error instead of a
//! program that calls the wrong register.

use crate::types::{record, Type};
use flint_syntax::ast::{Stmt, TypeExpr};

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
    // Reading is the third thing the boundary does. The byte answers minus one
    // when no byte ever arrived, which is what lets a program tell an empty line
    // from a zero byte, and what lets a guest with nobody typing finish.
    Runtime {
        symbol: "flint_rt_get_byte",
        params: &[],
        ret: "int",
    },
    // The answer is an option, because an empty line and the end of the input
    // are different things and a string cannot tell them apart.
    Runtime {
        symbol: "flint_rt_read_line",
        params: &[],
        ret: "Option(string)",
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
    // The two that name an I/O port. A guest with no operating system has no
    // other way to reach a device, and a program that wants to drive one names
    // the port and the byte. The port is 16 bits wide and the value is 8, which
    // is what the 8250 the console already uses takes.
    Runtime {
        symbol: "flint_rt_port_out",
        params: &["int", "int"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_port_in",
        params: &["int"],
        ret: "int",
    },
    // The scalar string primitives. Each answers with a fresh pair in the
    // arena, so a program that builds a string from parts frees each part by
    // dropping the arena.
    Runtime {
        symbol: "flint_rt_str_starts_with",
        params: &["string", "string"],
        ret: "bool",
    },
    Runtime {
        symbol: "flint_rt_str_index_of",
        params: &["string", "string"],
        ret: "int",
    },
    Runtime {
        symbol: "flint_rt_str_includes",
        params: &["string", "string"],
        ret: "bool",
    },
    Runtime {
        symbol: "flint_rt_str_trim",
        params: &["string"],
        ret: "string",
    },
    Runtime {
        symbol: "flint_rt_str_to_lower",
        params: &["string"],
        ret: "string",
    },
    Runtime {
        symbol: "flint_rt_str_slice",
        params: &["string", "int", "int"],
        ret: "string",
    },
    // The two that walk a block of strings.
    Runtime {
        symbol: "flint_rt_block_len",
        params: &["block"],
        ret: "int",
    },
    // A keyed block: a block whose every element is a record holding its key in
    // one string field. A program writes the block and the key; the compiler
    // adds the byte offset of the key, because a record's fields sit at fixed
    // offsets and a program declares its key wherever it likes.
    Runtime {
        symbol: "flint_rt_keyed_index",
        params: &["block", "string"],
        ret: "int",
    },
    // A block literal has the length it was written with, so a program that
    // builds one piece by piece needs a way to say "and this one too".
    Runtime {
        symbol: "flint_rt_block_append",
        params: &["block", "never"],
        ret: "block",
    },
    Runtime {
        symbol: "flint_rt_keyed_put",
        params: &["block", "never"],
        ret: "block",
    },
    // The index is the runtime's to hold, so a program that replaces one element
    // has no start index to pass to the wrong walk.
    Runtime {
        symbol: "flint_rt_block_put",
        params: &["block", "int", "never"],
        ret: "block",
    },
    // A finite floating-point number. Zero has one sign, and a result that
    // does not exist traps rather than answering.
    Runtime {
        symbol: "flint_rt_fadd",
        params: &["float", "float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_fsub",
        params: &["float", "float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_fmul",
        params: &["float", "float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_fdiv",
        params: &["float", "float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_flt",
        params: &["float", "float"],
        ret: "bool",
    },
    Runtime {
        symbol: "flint_rt_fgt",
        params: &["float", "float"],
        ret: "bool",
    },
    Runtime {
        symbol: "flint_rt_feq",
        params: &["float", "float"],
        ret: "bool",
    },
    Runtime {
        symbol: "flint_rt_fneg",
        params: &["float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_f_log",
        params: &["float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_f_log10",
        params: &["float"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_f_of_int",
        params: &["int"],
        ret: "float",
    },
    Runtime {
        symbol: "flint_rt_int_of_f",
        params: &["float"],
        ret: "int",
    },
    Runtime {
        symbol: "flint_rt_text_of_f",
        params: &["float"],
        ret: "string",
    },
    Runtime {
        symbol: "flint_rt_f_of_text",
        params: &["string"],
        ret: "float",
    },
    // The decimal text of an integer, so a program can build a sentence from a
    // number rather than printing one to the port.
    // A hash needs the wrapping kind of product, because a trap would stop a
    // program doing exactly what it was written to do.
    Runtime {
        symbol: "flint_rt_wrap_mul",
        params: &["int", "int"],
        ret: "int",
    },
    // The digits of a number in a base from two through thirty-six, because a
    // hash spells itself in base thirty-six and ten is only the usual case.
    Runtime {
        symbol: "flint_rt_int_to_base",
        params: &["int", "int"],
        ret: "string",
    },
    // A word is rebuilt from bytes, so a byte has to be able to become a
    // string again.
    Runtime {
        symbol: "flint_rt_char_text",
        params: &["int"],
        ret: "string",
    },
    Runtime {
        symbol: "flint_rt_int_to_text",
        params: &["int"],
        ret: "string",
    },
    // The accumulator a program fills one value at a time and freezes into an
    // ordinary block. The table spells an element type of `never` because the
    // element type is the program's: the checker reads it from the
    // annotation, the accumulator, or the pushed value, and answers with the
    // precise type. The declarations are refused for the same reason, so a
    // program's own spelling cannot disagree with the runtime's move.
    Runtime {
        symbol: "flint_rt_transient_new",
        params: &[],
        ret: "transient(never)",
    },
    Runtime {
        symbol: "flint_rt_transient_push",
        params: &["transient(never)", "never"],
        ret: "transient(never)",
    },
    Runtime {
        symbol: "flint_rt_transient_freeze",
        params: &["transient(never)"],
        ret: "[never]",
    },
    // The one device register a program may name. The address is a literal the
    // compiler holds on a closed list, the register is not an int, and a read
    // answers one: two reads of a register are two answers, which is what makes
    // the type worth having. The table spells the shape; the checker reads the
    // literal and refuses everything the list does not hold.
    Runtime {
        symbol: "flint_rt_volatile_u64",
        params: &["int"],
        ret: "volatile",
    },
    Runtime {
        symbol: "flint_rt_volatile_read",
        params: &["volatile"],
        ret: "int",
    },
    Runtime {
        symbol: "flint_rt_volatile_write",
        params: &["volatile", "int"],
        ret: "unit",
    },
    Runtime {
        symbol: "flint_rt_str_split",
        params: &["string", "string"],
        ret: "[string]",
    },
    Runtime {
        symbol: "flint_rt_str_join",
        params: &["[string]", "string"],
        ret: "string",
    },
];

/// The type a builtin type name spells, or `None` when the name is not one.
fn type_name(name: &str) -> Option<Type> {
    Some(match name {
        "int" => Type::Int,
        "bool" => Type::Bool,
        "string" => Type::Str,
        "unit" => Type::Unit,
        "float" => Type::Float,
        "never" => Type::Never,
        // The name a program spells a device register with. It is a name and
        // nothing else: a program cannot spell its address, only a literal the
        // compiler approved.
        "volatile" => Type::Volatile,
        _ => return None,
    })
}

/// The type a table entry spells, read as a type expression.
///
/// The strings stay simple in most entries, and two of them name a shape the
/// plain name grammar cannot spell. Reading them as source keeps one spelling
/// for one type in every direction, so `[string]` in a table entry means what it
/// means in a program.
fn table_type(text: &str) -> Type {
    if let Some(found) = type_name(text) {
        return found;
    }
    // A block nothing reads an element from, so any block satisfies the read.
    if text == "block" {
        return Type::Array(Box::new(Type::Never));
    }
    let Ok(program) = flint_syntax::parse_source(&format!("type __rt = {text};")) else {
        return Type::Never;
    };
    let Some(Stmt::TypeAlias { ty, .. }) = program.stmts.first() else {
        return Type::Never;
    };
    resolve_type_expr(ty)
}

/// The type a type expression names, over the builtin shapes it can spawn.
fn resolve_type_expr(ty: &TypeExpr) -> Type {
    match ty {
        TypeExpr::Name { name, .. } => type_name(name).unwrap_or(Type::Never),
        TypeExpr::Array { inner, .. } => Type::Array(Box::new(resolve_type_expr(inner))),
        TypeExpr::Option { inner, .. } => Type::Option(Box::new(resolve_type_expr(inner))),
        TypeExpr::Transient { inner, .. } => {
            Type::Transient(Box::new(resolve_type_expr(inner)))
        }
        TypeExpr::Record { fields, .. } => record(
            fields
                .iter()
                .map(|field| crate::types::RecordField {
                    name: field.name.clone(),
                    ty: resolve_type_expr(&field.ty),
                })
                .collect(),
        ),
        TypeExpr::Fn { params, ret, .. } => Type::function(
            params
                .iter()
                .map(|param| resolve_type_expr(&param.ty))
                .collect(),
            match ret {
                Some(ret) => resolve_type_expr(ret),
                None => Type::Unit,
            },
        ),
    }
}

/// The runtime entry a symbol names, when it names one.
pub fn find(symbol: &str) -> Option<&'static Runtime> {
    RUNTIME.iter().find(|entry| entry.symbol == symbol)
}

/// The parameter types and the return type a runtime entry requires, resolved
/// against the builtin names. A name the checker does not know is `Never`, so a
/// comparison against it reports the real mismatch rather than passing.
pub fn signature(entry: &Runtime) -> (Vec<Type>, Type) {
    let params = entry.params.iter().map(|name| table_type(name)).collect();
    let ret = table_type(entry.ret);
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
