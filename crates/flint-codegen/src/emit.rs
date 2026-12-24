//! The walk that turns a checked tree into x86-64 assembly.
//!
//! One machine word holds every value, and every expression leaves its value in
//! `rax`. A function keeps its locals and its scratch words in one frame
//! addressed from `rbp`, and the emitter pushes no operand, so `rsp` stays
//! aligned at every call.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use flint_check::types::{RecordField, Type};
use flint_lexer::Pos;
use flint_syntax::ast::{BinOp, Expr, Field, Param, Program, Stmt, TypeExpr, UnOp};

use crate::errors::{CodegenCode, CodegenError};
use crate::layout::{record_type, FieldSlot, RecordLayout, WORD};

/// The argument registers, in the order the convention fills them.
const ARG_REGS: [&str; 6] = ["%rdi", "%rsi", "%rdx", "%rcx", "%r8", "%r9"];

/// The signed minimum, which `idiv` refuses to divide by minus one.
const INT64_MIN: i64 = -9223372036854775808;

/// A runtime symbol a Flint declaration names with an empty body.
struct Bridge {
    /// The Flint parameter types the declaration writes, in order.
    params: &'static [&'static str],
    /// The Flint return type the declaration writes.
    ret: &'static str,
}

/// The positions of the parameters a bridge call expands, where a Flint string
/// becomes the two words that carry it.
fn string_params(params: &[&str]) -> Vec<usize> {
    params
        .iter()
        .enumerate()
        .filter(|(_, name)| **name == "string")
        .map(|(index, _)| index)
        .collect()
}

/// The runtime bridge a program may call, and how each symbol wants its
/// arguments.
const BRIDGE: &[(&str, Bridge)] = &[
    (
        "flint_rt_put_byte",
        Bridge {
            params: &["int"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_get_byte",
        Bridge {
            params: &[],
            ret: "int",
        },
    ),
    (
        "flint_rt_read_line",
        Bridge {
            params: &[],
            ret: "Option(string)",
        },
    ),
    (
        "flint_rt_put_i64",
        Bridge {
            params: &["int"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_put_bool",
        Bridge {
            params: &["bool"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_put_str",
        Bridge {
            params: &["string"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_exit_with",
        Bridge {
            params: &["int"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_port_out",
        Bridge {
            params: &["int", "int"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_port_in",
        Bridge {
            params: &["int"],
            ret: "int",
        },
    ),
    (
        "flint_rt_str_len",
        Bridge {
            params: &["string"],
            ret: "int",
        },
    ),
    (
        "flint_rt_str_at",
        Bridge {
            params: &["string", "int"],
            ret: "int",
        },
    ),
    // The scalar string primitives. Each answers with a fresh pair in the
    // arena, so a program that builds a string from parts frees each part by
    // dropping the arena.
    (
        "flint_rt_str_starts_with",
        Bridge {
            params: &["string", "string"],
            ret: "bool",
        },
    ),
    (
        "flint_rt_str_index_of",
        Bridge {
            params: &["string", "string"],
            ret: "int",
        },
    ),
    (
        "flint_rt_str_includes",
        Bridge {
            params: &["string", "string"],
            ret: "bool",
        },
    ),
    (
        "flint_rt_str_trim",
        Bridge {
            params: &["string"],
            ret: "string",
        },
    ),
    (
        "flint_rt_str_to_lower",
        Bridge {
            params: &["string"],
            ret: "string",
        },
    ),
    (
        "flint_rt_str_slice",
        Bridge {
            params: &["string", "int", "int"],
            ret: "string",
        },
    ),
    // The two that walk a block of strings.
    (
        "flint_rt_block_len",
        Bridge {
            params: &["block"],
            ret: "int",
        },
    ),
    (
        "flint_rt_keyed_index",
        Bridge {
            params: &["block", "string"],
            ret: "int",
        },
    ),
    (
        "flint_rt_volatile_u64",
        Bridge {
            params: &["int"],
            ret: "volatile",
        },
    ),
    (
        "flint_rt_volatile_read",
        Bridge {
            params: &["volatile"],
            ret: "int",
        },
    ),
    (
        "flint_rt_volatile_write",
        Bridge {
            params: &["volatile", "int"],
            ret: "unit",
        },
    ),
    (
        "flint_rt_transient_new",
        Bridge {
            params: &[],
            ret: "transient(never)",
        },
    ),
    (
        "flint_rt_transient_push",
        Bridge {
            params: &["transient(never)", "never"],
            ret: "transient(never)",
        },
    ),
    (
        "flint_rt_transient_freeze",
        Bridge {
            params: &["transient(never)"],
            ret: "[never]",
        },
    ),
    (
        "flint_rt_block_append",
        Bridge {
            params: &["block", "never"],
            ret: "block",
        },
    ),
    (
        "flint_rt_keyed_put",
        Bridge {
            params: &["block", "never"],
            ret: "block",
        },
    ),
    (
        "flint_rt_block_put",
        Bridge {
            params: &["block", "int", "never"],
            ret: "block",
        },
    ),
    (
        "flint_rt_wrap_mul",
        Bridge {
            params: &["int", "int"],
            ret: "int",
        },
    ),
    (
        "flint_rt_int_to_base",
        Bridge {
            params: &["int", "int"],
            ret: "string",
        },
    ),
    (
        "flint_rt_fadd",
        Bridge {
            params: &["float", "float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_fsub",
        Bridge {
            params: &["float", "float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_fmul",
        Bridge {
            params: &["float", "float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_fdiv",
        Bridge {
            params: &["float", "float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_f_log",
        Bridge {
            params: &["float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_f_log10",
        Bridge {
            params: &["float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_flt",
        Bridge {
            params: &["float", "float"],
            ret: "bool",
        },
    ),
    (
        "flint_rt_fgt",
        Bridge {
            params: &["float", "float"],
            ret: "bool",
        },
    ),
    (
        "flint_rt_feq",
        Bridge {
            params: &["float", "float"],
            ret: "bool",
        },
    ),
    (
        "flint_rt_fneg",
        Bridge {
            params: &["float"],
            ret: "float",
        },
    ),
    (
        "flint_rt_f_of_int",
        Bridge {
            params: &["int"],
            ret: "float",
        },
    ),
    (
        "flint_rt_int_of_f",
        Bridge {
            params: &["float"],
            ret: "int",
        },
    ),
    (
        "flint_rt_text_of_f",
        Bridge {
            params: &["float"],
            ret: "string",
        },
    ),
    (
        "flint_rt_f_of_text",
        Bridge {
            params: &["string"],
            ret: "float",
        },
    ),
    (
        "flint_rt_char_text",
        Bridge {
            params: &["int"],
            ret: "string",
        },
    ),
    (
        "flint_rt_int_to_text",
        Bridge {
            params: &["int"],
            ret: "string",
        },
    ),
    (
        "flint_rt_str_split",
        Bridge {
            params: &["string", "string"],
            ret: "[string]",
        },
    ),
    (
        "flint_rt_str_join",
        Bridge {
            params: &["[string]", "string"],
            ret: "string",
        },
    ),
];

/// The sixty-four bits a float literal names, or nothing when the text is not
/// one.
///
/// The language carries a float as its bits, and the literals it reads are the
/// decimals a program writes, so the text is parsed once here rather than in
/// every walk that meets it.
fn parse_float_bits(text: &str) -> Option<u64> {
    let value: f64 = text.parse().ok()?;
    // A value the language does not hold is refused at the literal, so a program
    // cannot write one down and then discover it later.
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 && value.is_sign_negative() {
        return None;
    }
    Some(value.to_bits())
}

/// What a name is bound to.
#[derive(Debug, Clone, PartialEq)]
enum Binding {
    /// A value `frames` up the lexical chain, at `offset` from that frame's
    /// base pointer. The offset is fixed where the binding is made, because the
    /// frame that holds the value has its own scratch words in it.
    Local {
        frames: usize,
        offset: isize,
        ty: Type,
    },
    /// A value the program binds at top level, in a slot of its own that no
    /// frame owns. A frame chain cannot reach one, because the caller of a
    /// function need not be the function that holds the binding.
    Global { symbol: String, ty: Type },
    /// A function this emitter defines.
    Fn { symbol: String, ty: Type },
    /// A runtime bridge symbol with no body of its own.
    Extern {
        name: String,
        ty: Type,
        /// The positions of the arguments a call expands, where a Flint string
        /// becomes the two words that carry it.
        string_params: Vec<usize>,
    },
}

/// One function this emitter has yet to write out.
#[derive(Debug, Clone)]
struct Declaration {
    /// The offset of the statement that declared it.
    key: usize,
    /// The position a diagnostic about the whole body points at.
    pos: Pos,
    symbol: String,
    name: String,
    params: Vec<Param>,
    ret: Option<TypeExpr>,
    body: Expr,
    /// The scopes the body sees, as they stood at the declaration.
    scopes: Vec<HashMap<String, Binding>>,
    frames: Vec<usize>,
}

/// Lower a whole program to assembly text.
pub fn emit(program: &Program) -> Result<String, Vec<CodegenError>> {
    let mut emitter = Emitter::new(program);
    emitter.run();
    if emitter.errors.is_empty() {
        Ok(emitter.finish())
    } else {
        Err(emitter.errors)
    }
}

/// The state a measurement walk has to be able to undo.
#[derive(Default)]
struct Walk {
    out: String,
    text: String,
    rodata: String,
    globals: String,
    id: usize,
    frame: usize,
    slots: usize,
    errors: Vec<CodegenError>,
    declared: Vec<Declaration>,
    scopes: Vec<HashMap<String, Binding>>,
    records: Vec<(Type, String)>,
    options: Vec<(Type, String)>,
    arrays: Vec<(Type, String)>,
    floats: Vec<(u64, String)>,
    resolving: Vec<String>,
    globals_used: usize,
    parks: usize,
    parks_used: bool,
    parks_approved: bool,
    /// How many times this body parked during the dry run. A park only pays
    /// when it executes often enough to amortize the push/pop of %r15, so a
    /// body with too few static park sites keeps frame words instead.
    static_parks: usize,
}

struct Emitter<'a> {
    program: &'a Program,
    /// Assembly for `.text`, in emission order.
    text: String,
    /// Static string pairs, in emission order.
    rodata: String,
    /// The unique label counter. One pass, so the numbering is deterministic.
    id: usize,
    errors: Vec<CodegenError>,
    aliases: HashMap<String, Type>,
    /// The declarations currently being resolved. A name found here refers to
    /// itself, and it is cut to an alias name rather than unfolded.
    resolving: Vec<String>,
    scopes: Vec<HashMap<String, Binding>>,
    /// One entry per scope: how many frames up that scope's values live.
    frames: Vec<usize>,
    /// Locals bound in the function being emitted.
    slots: usize,
    /// Scratch words the function being emitted needs.
    temps: usize,
    /// The frame's size in bytes, known before the body is written so a word can
    /// be addressed from `rsp` rather than from a frame pointer.
    frame: usize,
    /// Whether any function in the program reads a binding of an enclosing
    /// frame, which is the one case that needs the saved `rbp` link.
    frame_chain: bool,
    /// Declarations registered but not yet written out, in registration order.
    declared: Vec<Declaration>,
    /// Assembly for the function being emitted.
    out: String,
    /// One descriptor per record type the program compares, in need order.
    record_descriptors: Vec<(Type, String)>,
    /// One descriptor per option type the program compares, in need order.
    option_descriptors: Vec<(Type, String)>,
    /// One descriptor per block type the program compares, in need order.
    array_descriptors: Vec<(Type, String)>,
    /// One pair per distinct float literal, in need order.
    float_pairs: Vec<(u64, String)>,
    /// The return type of the function whose body is being written, which is
    /// what a returned value is built against.
    writing_ret: Option<Type>,
    /// The functions worth inlining, by name, and where each is declared.
    inlinable: HashMap<String, usize>,
    /// Every name the program reads anywhere, so a function no other statement
    /// names can be left unwritten.
    used: HashSet<String>,
    /// The label an inlined body's `return` jumps to. Set only while a body is
    /// being written at a call site, so a return answers the call instead of
    /// leaving the function that contains it.
    inline_end: Option<String>,
    /// How many left operands are waiting in a register while their right
    /// operand runs. Zero when none is, and one more for each operation the
    /// right operand contains.
    parks: usize,
    /// Whether the function being written parks a left operand in a register,
    /// which is what makes that function save the register at its entry.
    parks_used: bool,
    /// Whether the dry run approved parking for this function: a park only pays
    /// when the body contains a loop, so cold straight-line functions keep the
    /// frame words and pay no save/restore.
    parks_approved: bool,
    /// How many static park sites this body has. A park only pays when it
    /// executes often enough to amortize the push/pop of %r15, so a body with
    /// too few static park sites keeps frame words instead.
    static_parks: usize,
    /// How many global slots the program has needed.
    global_count: usize,
    /// The `.bss` slots the top-level bindings live in, in need order.
    globals_text: String,
}

impl<'a> Emitter<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            text: String::new(),
            rodata: String::new(),
            id: 0,
            errors: Vec::new(),
            aliases: HashMap::new(),
            resolving: Vec::new(),
            scopes: Vec::new(),
            frames: Vec::new(),
            slots: 0,
            temps: 0,
            frame: 0,
            frame_chain: false,
            declared: Vec::new(),
            out: String::new(),
            record_descriptors: Vec::new(),
            option_descriptors: Vec::new(),
            array_descriptors: Vec::new(),
            float_pairs: Vec::new(),
            writing_ret: None,
            inlinable: inlinable_functions(program),
            used: needed_names(&inlinable_functions(program), program),
            inline_end: None,
            parks: 0,
            parks_used: false,
            parks_approved: false,
            static_parks: 0,
            global_count: 0,
            globals_text: String::new(),
        }
    }

    fn run(&mut self) {
        // Pass one. Aliases are collected in source order, so a field type may
        // name an alias declared later in the file. Every top-level function is
        // bound here, so a function may call one declared later in the file.
        self.scopes = vec![HashMap::new()];
        self.frames = vec![0];
        for stmt in &self.program.stmts {
            match stmt {
                Stmt::TypeAlias { name, ty, .. } => {
                    // The name is on the stack while its own body is being
                    // resolved, so a self-reference inside it is cut rather
                    // than unfolded.
                    self.resolving.push(name.clone());
                    let resolved = self.resolve(ty, false);
                    self.resolving.pop();
                    self.aliases
                        .insert(name.clone(), flint_check::types::alias(name, resolved));
                }
                Stmt::FnDecl { name, body, .. } => {
                    let empty = matches!(&**body, Expr::Block { stmts, .. } if stmts.is_empty());
                    if empty {
                        // An empty body names a runtime symbol, so it binds to
                        // that symbol rather than to code this file emits. A
                        // plain function binding would emit a call to a symbol
                        // no archive defines.
                        //
                        // The signature comes from the same resolver the
                        // free-function walk uses, which reads the table's
                        // spelling as source. A builtin lookup here answered
                        // `unit` for every entry whose spelling is not a plain
                        // name -- `[string]`, `Option(string)`,
                        // `transient(never)`, `volatile`, `block` -- so a
                        // declaration of one of those bound every call to a type
                        // the checker never answers, and the two stages read one
                        // program two ways.
                        if BRIDGE.iter().any(|(symbol, _)| symbol == name) {
                            if let Some(binding) = bridge_of(name) {
                                self.scopes[0].insert(name.clone(), binding);
                                continue;
                            }
                        }
                    }
                    let symbol = self.fresh_symbol(name);
                    let ty = self.signature_type(stmt);
                    self.scopes[0].insert(name.clone(), Binding::Fn { symbol, ty });
                }
                _ => {}
            }
        }
        self.emit_main();
    }

    /// The Flint type of a declaration's signature.
    fn signature_type(&mut self, stmt: &Stmt) -> Type {
        let Stmt::FnDecl { params, ret, .. } = stmt else {
            return Type::Never;
        };
        let params_ty: Vec<Type> = params
            .iter()
            .map(|param| self.resolve(&param.ty, false))
            .collect();
        let ret_ty = match ret {
            Some(ret) => self.resolve(ret, false),
            None => Type::Unit,
        };
        Type::function(params_ty, ret_ty)
    }

    /// The entry symbol the driver links against.
    fn emit_main(&mut self) {
        self.slots = 0;
        self.temps = need_block(&self.inlinable, self.program, &self.program.stmts);
        self.frame_chain = program_needs_frame_chain(self.program);
        let (frame, _parks, parks_approved) =
            self.measure_stmts(&self.program.stmts, None);
        self.frame = frame;
        // The register is parked afresh in this body: the walk that measured the
        // frame may have parked in one, and this body is a different one.
        self.parks = 0;
        // parks_used starts false for the real emission; it becomes true only
        // if parking actually happens, which requires parks_approved.
        self.parks_used = false;
        self.parks_approved = parks_approved;
        let saved = std::mem::take(&mut self.out);
        let ty = self.stmts(&self.program.stmts, 0);
        self.frame = frame;
        let body = std::mem::replace(&mut self.out, saved);
        self.text.push_str("    .globl flint_main\n");
        self.text.push_str("flint_main:\n");
        self.prologue(0, body);
        self.exit_status(ty);
    }

    /// `push rbp`, the frame, and the argument stores of one function.
    ///
    /// The guard runs after the frame is on the stack, so a function whose own
    /// frame crosses the floor traps with a message instead of writing over
    /// whatever sits below the stack.
    ///
    /// A function that parks a left operand also saves the register it parked
    /// in, because the caller may have one of its own waiting there across the
    /// call this body was reached by. The saved word costs the frame one push
    /// and every exit one pop, and the frame grows a word to stay aligned at
    /// the calls: an entry stack is eight past a multiple of sixteen, and every
    /// exit from here restores exactly that.
    fn prologue(&mut self, params: usize, body: String) {
        let frame = frame_bytes(self.slots, self.temps);
        self.frame = frame;
        let guard = self.label("stackguard");
        let saved = self.parks_approved;
        if self.frame_chain {
            // The link is what a nested function walks to reach this frame, and
            // the push is what makes one. The saved register goes below the
            // link, so the link stays the word `rbp` names.
            if saved {
                self.text.push_str("    pushq %r15\n");
            }
            self.text.push_str("    pushq %rbp\n");
            self.text.push_str("    movq %rsp, %rbp\n");
            let reserved = if saved { frame + WORD } else { frame };
            if reserved > 0 {
                self.text.push_str(&format!("    subq ${reserved}, %rsp\n"));
            }
        } else {
            // One instruction reserves the frame and keeps the stack aligned: a
            // call leaves `rsp` eight past a multiple of sixteen, and a frame
            // that is a multiple of sixteen plus eight restores it.
            let reserved = frame + if saved { 2 * WORD } else { WORD };
            if saved {
                self.text.push_str("    pushq %r15\n");
            }
            self.text.push_str(&format!("    subq ${reserved}, %rsp\n"));
        }
        self.text
            .push_str("    cmpq FLINT_STACK_FLOOR(%rip), %rsp\n");
        self.text.push_str(&format!("    jb {guard}\n"));
        for (index, reg) in ARG_REGS.iter().enumerate().take(params) {
            self.text
                .push_str(&format!("    movq {reg}, {}\n", self.local_slot(index)));
        }
        self.text.push_str(&body);
        let epilogue = self.epilogue();
        if !body.ends_with(&epilogue) {
            self.text.push_str(&epilogue);
        }
        self.text
            .push_str(&format!("{guard}:\n    call flint_rt_stack_overflow\n"));
    }

    /// The tail of the function being written: the frame given back and the
    /// saved register read back into it, in that order.
    ///
    /// Uses parks_approved (not parks_used) so the epilogue agrees with the
    /// prologue and every return: if any exit pops %r15, the prologue pushed it.
    fn epilogue(&self) -> String {
        let frame = self.frame;
        if self.frame_chain {
            if self.parks_approved {
                return "    leave\n    popq %r15\n    ret\n".to_string();
            }
            return "    leave\n    ret\n".to_string();
        }
        let reserved = frame + if self.parks_approved { 2 * WORD } else { WORD };
        if self.parks_approved {
            return format!("    addq ${reserved}, %rsp\n    popq %r15\n    ret\n");
        }
        format!("    addq ${reserved}, %rsp\n    ret\n")
    }

    /// `flint_main` reports zero unless the program's value is a number.
    fn exit_status(&mut self, ty: Type) {
        if !matches!(ty, Type::Int | Type::Never) {
            // The tail of a function is not always the epilogue, because a
            // guard block may follow it, so the own epilogue is searched for.
            let epilogue = self.epilogue();
            let at = self.text.rfind(epilogue.as_str()).unwrap_or(self.text.len());
            self.text.insert_str(at, "    xorl %eax, %eax\n");
        }
    }

    /// The address of local `index` in the frame being emitted.
    /// The address of local `index` of the frame being written.
    fn local_slot(&self, index: usize) -> String {
        self.slot_address(self.temps + index + 1)
    }

    /// The address of a local the frame being wrote binds, as a number.
    fn local_offset(&self, index: usize) -> isize {
        -((self.temps + index + 1) as isize) * WORD as isize
    }

    /// The address of scratch word `index`.
    /// The offset of scratch word `index`, as a number.
    fn temp_offset(&self, index: usize) -> isize {
        -((index + 1) as isize) * WORD as isize
    }

    fn temp_slot(&self, index: usize) -> String {
        self.slot_address(index + 1)
    }

    /// The address of the word `index` slots below `rbp`.
    /// Everything the walk mutates, kept so a measurement can be undone.
    ///
    /// The walk writes text, burns labels, allocates words, declares bindings,
    /// and emits the declarations a nested function registers, so all of it has
    /// to come back exactly as it was or the real emission produces two of
    /// everything.
    fn take_walk(&mut self) -> Walk {
        // A copy, not a move: the walk that follows is the walk that allocates
        // the words, so it has to run against the state it will run against.
        Walk {
            out: self.out.clone(),
            text: self.text.clone(),
            rodata: self.rodata.clone(),
            globals: self.globals_text.clone(),
            id: self.id,
            frame: self.frame,
            slots: self.slots,
            errors: self.errors.clone(),
            declared: self.declared.clone(),
            scopes: self.scopes.clone(),
            records: self.record_descriptors.clone(),
            options: self.option_descriptors.clone(),
            arrays: self.array_descriptors.clone(),
            floats: self.float_pairs.clone(),
            resolving: self.resolving.clone(),
            globals_used: self.global_count,
            parks: self.parks,
            parks_used: self.parks_used,
            parks_approved: self.parks_approved,
            static_parks: self.static_parks,
        }
    }

    fn put_walk(&mut self, walk: Walk) {
        self.out = walk.out;
        self.text = walk.text;
        self.rodata = walk.rodata;
        self.globals_text = walk.globals;
        self.id = walk.id;
        self.frame = walk.frame;
        self.slots = walk.slots;
        self.errors = walk.errors;
        self.declared = walk.declared;
        self.scopes = walk.scopes;
        self.record_descriptors = walk.records;
        self.option_descriptors = walk.options;
        self.array_descriptors = walk.arrays;
        self.float_pairs = walk.floats;
        self.resolving = walk.resolving;
        self.global_count = walk.globals_used;
        self.parks = walk.parks;
        self.parks_used = walk.parks_used;
        self.parks_approved = walk.parks_approved;
        self.static_parks = walk.static_parks;
    }

    /// The frame a body needs, in bytes, and whether it parks a left operand.
    ///
    /// A word's offset from `rsp` is measured from the frame's far end, so the
    /// frame's size has to be known before the body is written and the body is
    /// what allocates the words. The body is therefore walked once into nothing:
    /// the same walk, the same allocation, and the only things kept are the
    /// counts.
    ///
    /// The park is kept for a second reason: a `return` written before the
    /// operation that parks still has to give the register back, because the
    /// prologue that saves it is one instruction at the top of the function and
    /// not one per park. Every exit of a function that parks anywhere must
    /// restore it, so the answer is known before the body is written.
    fn measure_frame(
        &mut self,
        body: &Expr,
        ty: Option<&Type>,
        self_name: Option<&str>,
    ) -> (usize, bool, bool) {
        let walk = self.take_walk();
        self.parks = 0;
        self.parks_used = false;
        self.static_parks = 0;
        // The dry run must park freely to discover whether the body would park;
        // the loop test below decides whether to keep the park for real.
        self.parks_approved = true;
        let _ = self.expr(body, ty, 0);
        let needed = self.slots;
        let parks = self.parks_used;
        let static_parks = self.static_parks;
        self.put_walk(walk);
        // A park only pays when the body loops or recurses and has enough
        // static park sites to amortize the push/pop of %r15. Cold straight-line
        // functions and functions with only one parking site keep frame words.
        let parks_approved = parks && body_has_loop(body, self_name) && static_parks >= 2;
        (frame_bytes(needed, self.temps), parks, parks_approved)
    }

    /// The frame a list of statements needs, which is what a program at the top
    /// level is: its `let`s allocate words exactly as a function's body does.
    fn measure_stmts(
        &mut self,
        stmts: &[Stmt],
        self_name: Option<&str>,
    ) -> (usize, bool, bool) {
        let walk = self.take_walk();
        self.parks = 0;
        self.parks_used = false;
        self.static_parks = 0;
        self.parks_approved = true;
        let _ = self.stmts(stmts, 0);
        let needed = self.slots;
        let parks = self.parks_used;
        let static_parks = self.static_parks;
        self.put_walk(walk);
        let parks_approved = parks && body_has_stmts_loop(stmts, self_name) && static_parks >= 2;
        (frame_bytes(needed, self.temps), parks, parks_approved)
    }

    fn slot_address(&self, index: usize) -> String {
        if self.frame_chain {
            return format!("{}(%rbp)", -(index as isize) * WORD as isize);
        }
        format!("{}(%rsp)", self.frame as isize - index as isize * WORD as isize)
    }

    /// Write one instruction into the function being emitted.
    fn line(&mut self, instruction: &str) {
        self.out.push_str("    ");
        self.out.push_str(instruction);
        self.out.push('\n');
    }

    fn label(&mut self, prefix: &str) -> String {
        let label = format!(".L{prefix}_{}", self.id);
        self.id += 1;
        label
    }

    fn error(&mut self, code: CodegenCode, pos: Pos, message: String) {
        self.errors.push(CodegenError::new(code, pos, message));
    }

    /// The whole file, in section order.
    fn finish(&self) -> String {
        let mut text = String::new();
        text.push_str("    .text\n");
        text.push_str(&peephole(&self.text));
        // Both helpers are weak, so the guest archive's own definitions win when
        // the generated code links against them and this hosted archive, which
        // defines neither, takes these.
        text.push_str("    .weak _start\n_start:\n");
        text.push_str("    xorl %ebp, %ebp\n");
        text.push_str("    call flint_rt_init_stack\n");
        text.push_str("    call flint_main\n");
        text.push_str("    movl %eax, %edi\n");
        text.push_str("    movl $231, %eax\n");
        text.push_str("    syscall\n");
        text.push_str("    ud2\n");
        // The runtime archive holds one object with both allocators, so a link
        // that reaches the arena reaches `memset`. A byte loop answers it.
        text.push_str("    .weak memset\nmemset:\n");
        text.push_str("    movq %rdx, %rax\n");
        text.push_str(".Lmemset_loop:\n");
        text.push_str("    testq %rdx, %rdx\n");
        text.push_str("    jz .Lmemset_done\n");
        text.push_str("    movb %sil, (%rdi)\n");
        text.push_str("    incq %rdi\n");
        text.push_str("    decq %rdx\n");
        text.push_str("    jmp .Lmemset_loop\n");
        text.push_str(".Lmemset_done:\n");
        text.push_str("    ret\n");
        if !self.rodata.is_empty() {
            text.push_str("    .section .rodata\n");
            text.push_str(&self.rodata);
        }
        if !self.globals_text.is_empty() {
            text.push_str(
                "    .bss
",
            );
            text.push_str(&self.globals_text);
        }
        text.push_str("    .section .note.GNU-stack,\"\",@progbits\n");
        text
    }
}

/// Rewrites over the finished text, each one removing an instruction that
/// carries no work.
///
/// The corpus profile names the two shapes worth removing and prices them:
/// 4,296,355 of 89,405,113 executed instructions, 4.81%. A `setcc` widens its
/// byte into a word so a word test can read it, and a test of the byte reads
/// the same flags. An overflow trap sits behind the fall-through of its own
/// conditional, so the unconditional jump over it is one instruction of pure
/// indirection, and inverting the conditional deletes it.
///
/// Cranelift's `MachBuffer` is the precedent: a streaming pass that inverts
/// conditionals and threads jumps, measured at about 25% of compile plus run
/// on bz2, replacing nine in-place LLVM passes.
fn peephole(text: &str) -> String {
    // A fold that merges lines hands its result to the fold after it, which
    // then sees a shape the raw text never held. The pass therefore runs until
    // it stops changing, which is what lets the compare fold read the compare
    // the immediate fold wrote.
    //
    // The pass runs over the whole file, so one function's folds can hand a
    // shape to another function's fold and the round count belongs to the
    // file rather than to a function. The cap is a stopping rule, not a
    // budget: a file that reaches it has folds left undone, and the trace
    // says which.
    let mut current = text.to_string();
    let mut seen = std::collections::HashSet::new();
    seen.insert(hash_of(&current));
    for round in 0..PEEPHOLE_ROUNDS {
        let next = peephole_once(&current);
        if next == current {
            if std::env::var_os("FLINT_PEEPHOLE_TRACE").is_some() {
                eprintln!("peephole: converged after {round} rounds");
            }
            return next;
        }
        // A fold that undoes another fold would have the pass walk a circle
        // forever. The texts seen so far are hashed rather than kept, because
        // the pass is over a whole file and a file is large.
        if !seen.insert(hash_of(&next)) {
            if std::env::var_os("FLINT_PEEPHOLE_TRACE").is_some() {
                eprintln!("peephole: the folds are circling after {round} rounds");
            }
            return next;
        }
        current = next;
    }
    if std::env::var_os("FLINT_PEEPHOLE_TRACE").is_some() {
        eprintln!("peephole: hit the cap after {PEEPHOLE_ROUNDS} rounds");
    }
    current
}

/// A fingerprint of a text, for telling one round's output from another's.
fn hash_of(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// How many times the peephole pass runs over a file before it is told to stop.
const PEEPHOLE_ROUNDS: usize = 64;

fn peephole_once(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let first = lines[i].trim_start();
        if let Some((rewritten, take)) = fold_comparison_branch(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if first.strip_prefix("set").is_some() {
            if let Some(rewritten) = widen_test(&lines, i) {
                out.extend(rewritten);
                i += 4;
                continue;
            }
        }
        if first.starts_with("jo ") {
            if let Some(rewritten) = inline_trap(&lines, i) {
                out.extend(rewritten);
                i += 5;
                continue;
            }
        }
        if let Some(target) = first.strip_prefix("jmp ") {
            if lines.get(i + 1).map(|l| l.trim()) == Some(&format!("{target}:")) {
                i += 1;
                continue;
            }
        }
        if first.starts_with("movq $") && first.ends_with(", %rax") {
            if let Some(rewritten) = fold_immediate_compare(&lines, i) {
                out.extend(rewritten);
                i += 4;
                continue;
            }
        }
        if first.starts_with("movq $") {
            if let Some((rewritten, take)) = fold_immediate_arith(&lines, i) {
                out.extend(rewritten);
                i += take;
                continue;
            }
        }
        if let Some(rewritten) = fold_zero_idiom(first) {
            out.push(rewritten);
            i += 1;
            continue;
        }
        if let Some(rewritten) = fold_load_through_rax(&lines, i) {
            out.extend(rewritten);
            i += 2;
            continue;
        }
        if let Some((rewritten, take)) = fold_copy_coalesce(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = fold_dead_reg_store(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = fold_store_load(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = fold_arith_identity(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some(rewritten) = fold_memory_arith(&lines, i) {
            out.extend(rewritten);
            i += 3;
            continue;
        }
        if let Some((rewritten, take)) = repeated_pair_load(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = fold_loop_tail(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = park_reload(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        if let Some((rewritten, take)) = fold_dead_store(&lines, i) {
            out.extend(rewritten);
            i += take;
            continue;
        }
        out.push(lines[i].to_string());
        i += 1;
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// `setcc %al`, `movzbq %al, %rax`, `testq %rax, %rax`, `jcc` becomes two
/// instructions, because a byte test reads the flags a word test reads.
fn widen_test(lines: &[&str], i: usize) -> Option<Vec<String>> {
    let set = lines[i].trim_start();
    let widen = lines.get(i + 1)?.trim_start();
    let test = lines.get(i + 2)?.trim_start();
    let jump = lines.get(i + 3)?.trim_start();
    let register = widen.strip_prefix("movzbq %al, ")?;
    if test != format!("testq {register}, {register}") {
        return None;
    }
    if !jump.starts_with('j') || jump.starts_with("jmp") {
        return None;
    }
    if !set.ends_with("%al") {
        return None;
    }
    Some(vec![
        lines[i].to_string(),
        "    testb %al, %al".to_string(),
        lines[i + 3].to_string(),
    ])
}

/// `jo A`, `jmp B`, `A:`, `call flint_rt_overflow`, `B:` becomes `jno B`, the
/// call, and `B:`. The trap answers the overflow, so it is only reached when
/// the flag is set, and inverting the branch removes the jump over it.
fn inline_trap(lines: &[&str], i: usize) -> Option<Vec<String>> {
    let over = lines[i].trim_start().strip_prefix("jo ")?;
    let jump = lines.get(i + 1)?.trim_start();
    let done = jump.strip_prefix("jmp ")?;
    if lines.get(i + 2)?.trim_start() != format!("{over}:") {
        return None;
    }
    if lines.get(i + 3)?.trim_start() != "call flint_rt_overflow" {
        return None;
    }
    if lines.get(i + 4)?.trim_start() != format!("{done}:") {
        return None;
    }
    Some(vec![
        format!("    jno {done}"),
        format!("{over}:"),
        "    call flint_rt_overflow".to_string(),
        format!("{done}:"),
    ])
}

impl Binding {
    /// The same binding, one frame further up the chain.
    fn lift(&self) -> Self {
        match self {
            Binding::Local { frames, offset, ty } => Binding::Local {
                frames: frames + 1,
                offset: *offset,
                ty: ty.clone(),
            },
            other => other.clone(),
        }
    }
}

/// Bytes of frame a function with `slots` locals and `temps` scratch words
/// needs, rounded up so `rsp` stays aligned at every call.
fn frame_bytes(slots: usize, temps: usize) -> usize {
    ((slots + temps) * WORD).div_ceil(16) * 16
}

/// Whether a call names one of the two keyed bridge symbols.
///
/// The emitter adds a word to the register list for those two, so the frame has
/// to reserve it. The check is the same here as there, because the callee of a
/// keyed call is always a plain name.
fn keyed_call(callee: &Expr) -> bool {
    matches!(
        callee,
        Expr::Var { name, .. }
            if name == "flint_rt_keyed_index" || name == "flint_rt_keyed_put"
    )
}

/// Whether an operand answers with one register and touches no other.
///
/// A literal and a variable read both leave their value in `%rax` and write
/// nothing else, so the left one can be parked in `%rcx` while the right one is
/// built. Anything else may clobber `%rcx`, so it keeps the slots.
fn simple_operand(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Int { .. } | Expr::Bool { .. } | Expr::Var { .. }
    )
}

/// Whether a body contains a loop or self-recursion, which is what makes a
/// parked left operand execute often enough to amortize the save/restore of a
/// callee-saved register. Straight-line functions pay the save/restore for
/// at most one park, so they keep the frame words instead.
///
/// `self_name` names the function whose body is being checked; a call to that
/// name is self-recursion and counts as a loop.
fn body_has_loop(body: &Expr, self_name: Option<&str>) -> bool {
    match body {
        Expr::Block { stmts, .. } => body_has_stmts_loop(stmts, self_name),
        Expr::If { cond, then_branch, else_branch, .. } => {
            body_has_loop(cond, self_name)
                || body_has_loop(then_branch, self_name)
                || else_branch
                    .as_ref()
                    .is_some_and(|b| body_has_loop(b, self_name))
        }
        Expr::Match { subject, arms, .. } => {
            body_has_loop(subject, self_name)
                || arms.iter().any(|arm| body_has_loop(&arm.body, self_name))
        }
        Expr::Call { callee, args, .. } => {
            // A call to the function's own name is self-recursion: a back edge
            // that makes the body execute many times.
            let self_recursive = if let Expr::Var { name, .. } = callee.as_ref() {
                self_name.is_some_and(|n| name == n)
            } else {
                false
            };
            self_recursive
                || body_has_loop(callee.as_ref(), self_name)
                || args.iter().any(|a| body_has_loop(a, self_name))
        }
        Expr::Binary { lhs, rhs, .. } => body_has_loop(lhs, self_name) || body_has_loop(rhs, self_name),
        Expr::Unary { operand, .. } => body_has_loop(operand, self_name),
        Expr::Index { object, index, .. } => {
            body_has_loop(object, self_name) || body_has_loop(index, self_name)
        }
        Expr::Array { elements, .. } => elements.iter().any(|e| body_has_loop(e, self_name)),
        Expr::FieldAccess { object, .. } => body_has_loop(object, self_name),
        Expr::Record { fields, spread, .. } => {
            fields.iter().any(|f| body_has_loop(&f.value, self_name))
                || spread.iter().any(|s| body_has_loop(s, self_name))
        }
        _ => false,
    }
}

fn body_has_stmts_loop(stmts: &[Stmt], self_name: Option<&str>) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Stmt::While { .. } | Stmt::For { .. } => true,
        Stmt::Let { init, .. } => body_has_loop(init, self_name),
        Stmt::LetSome { init, otherwise, .. } => {
            body_has_loop(init, self_name) || body_has_stmts_loop(otherwise, self_name)
        }
        Stmt::Expr(expr) => body_has_loop(expr, self_name),
        Stmt::Return { value, .. } => value.iter().any(|v| body_has_loop(v, self_name)),
        Stmt::Assert { cond, message, .. } => {
            body_has_loop(cond, self_name) || body_has_loop(message, self_name)
        }
        _ => false,
    })
}

/// Scratch words one expression needs at depth zero.
/// Whether a statement performs a call anywhere inside it.
/// The names a program still needs after the calls that inline are gone.
///
/// A call that inlines leaves no reference to the function it called, so a
/// function every call to which inlines is written by nothing that runs. The
/// same walk counts a name read as a value, which is a use no inliner removes.
fn needed_names(inlinable: &HashMap<String, usize>, program: &Program) -> HashSet<String> {
    let mut found = HashSet::new();
    for stmt in &program.stmts {
        match stmt {
            Stmt::FnDecl { body, .. } => collect_vars(inlinable, program, body, &mut found),
            Stmt::Let { init, .. } => collect_vars(inlinable, program, init, &mut found),
            Stmt::Expr(expr) => collect_vars(inlinable, program, expr, &mut found),
            Stmt::Assert { cond, message, .. } => {
                collect_vars(inlinable, program, cond, &mut found);
                collect_vars(inlinable, program, message, &mut found);
            }
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    collect_vars(inlinable, program, value, &mut found);
                }
            }
            Stmt::LetSome {
                init, otherwise, ..
            } => {
                collect_vars(inlinable, program, init, &mut found);
                for stmt in otherwise {
                    collect_stmt_vars(inlinable, program, stmt, &mut found);
                }
            }
            Stmt::For { from, to, body, .. } => {
                collect_vars(inlinable, program, from, &mut found);
                collect_vars(inlinable, program, to, &mut found);
                collect_vars(inlinable, program, body, &mut found);
            }
            Stmt::While { cond, body, .. } => {
                collect_vars(inlinable, program, cond, &mut found);
                collect_vars(inlinable, program, body, &mut found);
            }
            Stmt::Use { .. } | Stmt::TypeAlias { .. } => {}
        }
    }
    found.insert("main".to_string());
    found
}

fn collect_vars(
    inlinable: &HashMap<String, usize>,
    program: &Program,
    expr: &Expr,
    found: &mut HashSet<String>,
) {
    match expr {
        Expr::Var { name, .. } => {
            found.insert(name.clone());
        }
        Expr::Call { callee, args, .. } => {
            // Always record the callee name so its body is emitted even when
            // the call is inlined at some call sites. The caller might itself
            // not be inlined everywhere, so the callee still needs to exist
            // as a symbol. Extern/bridge names are added too but have no
            // effect because they are not Stmt::FnDecl and register_function
            // skips them.
            collect_vars(inlinable, program, callee, found);
            for arg in args {
                collect_vars(inlinable, program, arg, found);
            }
        }
        Expr::Some { value, .. } => collect_vars(inlinable, program, value, found),
        Expr::Match { subject, arms, .. } => {
            collect_vars(inlinable, program, subject, found);
            for arm in arms {
                collect_vars(inlinable, program, &arm.body, found);
            }
        }
        Expr::Unary { operand, .. } => collect_vars(inlinable, program, operand, found),
        Expr::Binary { lhs, rhs, .. } => {
            collect_vars(inlinable, program, lhs, found);
            collect_vars(inlinable, program, rhs, found);
        }
        Expr::Index { object, index, .. } => {
            collect_vars(inlinable, program, object, found);
            collect_vars(inlinable, program, index, found);
        }
        Expr::Array { elements, .. } => {
            for element in elements {
                collect_vars(inlinable, program, element, found);
            }
        }
        Expr::FieldAccess { object, .. } => collect_vars(inlinable, program, object, found),
        Expr::Record { fields, spread, .. } => {
            for field in fields {
                collect_vars(inlinable, program, &field.value, found);
            }
            if let Some(spread) = spread {
                collect_vars(inlinable, program, spread, found);
            }
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_vars(inlinable, program, cond, found);
            collect_vars(inlinable, program, then_branch, found);
            if let Some(else_branch) = else_branch {
                collect_vars(inlinable, program, else_branch, found);
            }
        }
        Expr::Block { stmts, .. } => {
            for stmt in stmts {
                collect_stmt_vars(inlinable, program, stmt, found);
            }
        }
        Expr::Float { .. }
        | Expr::Int { .. }
        | Expr::Bool { .. }
        | Expr::Str { .. }
        | Expr::None { .. } => {}
    }
}

fn collect_stmt_vars(
    inlinable: &HashMap<String, usize>,
    program: &Program,
    stmt: &Stmt,
    found: &mut HashSet<String>,
) {
    match stmt {
        Stmt::Assert { cond, message, .. } => {
            collect_vars(inlinable, program, cond, found);
            collect_vars(inlinable, program, message, found);
        }
        Stmt::Let { init, .. } => collect_vars(inlinable, program, init, found),
        Stmt::Expr(expr) => collect_vars(inlinable, program, expr, found),
        Stmt::Return { value, .. } => {
            if let Some(value) = value {
                collect_vars(inlinable, program, value, found);
            }
        }
        Stmt::LetSome {
            init, otherwise, ..
        } => {
            collect_vars(inlinable, program, init, found);
            for stmt in otherwise {
                collect_stmt_vars(inlinable, program, stmt, found);
            }
        }
        Stmt::For { from, to, body, .. } => {
            collect_vars(inlinable, program, from, found);
            collect_vars(inlinable, program, to, found);
            collect_vars(inlinable, program, body, found);
        }
        Stmt::While { cond, body, .. } => {
            collect_vars(inlinable, program, cond, found);
            collect_vars(inlinable, program, body, found);
        }
        Stmt::Use { .. } | Stmt::TypeAlias { .. } | Stmt::FnDecl { .. } => {}
    }
}

/// The functions a program defines that are worth inlining.
///
/// A function whose body calls nothing cannot recurse, so inlining it cannot
/// begin another inline and its depth is bounded by its own size. An empty body
/// declares a runtime symbol rather than defining a function, so it is left
/// alone.
fn inlinable_functions(program: &Program) -> HashMap<String, usize> {
    let mut found = HashMap::new();
    // Names of every Flint function declared in the program, including nested
    // ones. Calls to these names target Flint functions whose bodies must be
    // emitted; calls to any other name target extern/bridge functions that
    // always exist in the runtime archive and never block inlining.
    let flint_fn_names: HashSet<String> = collect_all_fn_names(program);
    // Fixed-point computation: a function whose body calls only functions
    // already in `found` (or extern functions, or no functions at all) can
    // itself be inlined. Iterate until no new functions are added, so a chain
    // like loop -> show_if_odd -> even_odd all become inlinable even though
    // each level calls the one below it.
    let mut changed = true;
    while changed {
        changed = false;
        for (index, stmt) in program.stmts.iter().enumerate() {
            let Stmt::FnDecl {
                name, params, body, ..
            } = stmt
            else {
                continue;
            };
            if found.contains_key(name) {
                continue;
            }
            if params.len() > ARG_REGS.len() {
                continue;
            }
            // An empty body declares a runtime/bridge symbol; it must not be
            // inlined. A non-empty body qualifies when every call inside it
            // targets a function already in `found`, an extern function, or no
            // function at all.
            match &**body {
                Expr::Block { stmts, .. } if stmts.is_empty() => continue,
                _ => {
                    if !body_all_calls_inlinable(body, &found, &flint_fn_names) {
                        continue;
                    }
                }
            }
            found.insert(name.clone(), index);
        }
    }
    found
}

/// Whether every call inside `body` targets a function in `found`, an extern
/// function, or no function at all. Mirrors `expr_calls`/`stmt_calls` but uses
/// the inlinable set instead of treating every call as a blocker. Calls to
/// extern/bridge functions (names not in `flint_fn_names`) never block
/// inlining because those symbols always exist in the runtime archive.
/// Whether every call inside `body` targets a function in `found`, an extern
/// function, or no function at all. Mirrors `expr_calls`/`stmt_calls` but uses
/// the inlinable set instead of treating every call as a blocker. Calls to
/// extern/bridge functions (names not in `flint_fn_names`) never block
/// inlining because those symbols always exist in the runtime archive.
fn body_all_calls_inlinable(
    body: &Expr,
    found: &HashMap<String, usize>,
    flint_fn_names: &HashSet<String>,
) -> bool {
    match body {
        Expr::Call { callee, .. } => {
            if let Expr::Var { name, .. } = callee.as_ref() {
                // A call to a Flint function must target an inlinable function.
                // A call to an extern/bridge function always exists in the
                // runtime archive and never blocks inlining.
                if flint_fn_names.contains(name.as_str()) {
                    found.contains_key(name)
                } else {
                    true
                }
            } else {
                false // indirect call: cannot prove it targets an inlinable fn
            }
        }
        Expr::Block { stmts, .. } => {
            stmts.iter()
                .all(|stmt| stmt_all_calls_inlinable(stmt, found, flint_fn_names))
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            expr_all_calls_inlinable(cond, found, flint_fn_names)
                && expr_all_calls_inlinable(then_branch, found, flint_fn_names)
                && else_branch
                    .as_ref()
                    .is_none_or(|e| expr_all_calls_inlinable(e, found, flint_fn_names))
        }
        Expr::Some { value, .. } => expr_all_calls_inlinable(value, found, flint_fn_names),
        Expr::Match { subject, arms, .. } => {
            expr_all_calls_inlinable(subject, found, flint_fn_names)
                && arms.iter().all(|arm| expr_all_calls_inlinable(&arm.body, found, flint_fn_names))
        }
        Expr::Unary { operand, .. } => expr_all_calls_inlinable(operand, found, flint_fn_names),
        Expr::Binary { lhs, rhs, .. } => {
            expr_all_calls_inlinable(lhs, found, flint_fn_names)
                && expr_all_calls_inlinable(rhs, found, flint_fn_names)
        }
        Expr::Index { object, index, .. } => {
            expr_all_calls_inlinable(object, found, flint_fn_names)
                && expr_all_calls_inlinable(index, found, flint_fn_names)
        }
        Expr::Array { elements, .. } => {
            elements.iter().all(|e| expr_all_calls_inlinable(e, found, flint_fn_names))
        }
        Expr::FieldAccess { object, .. } => {
            expr_all_calls_inlinable(object, found, flint_fn_names)
        }
        Expr::Record { fields, .. } => {
            fields.iter().all(|field| expr_all_calls_inlinable(&field.value, found, flint_fn_names))
        }
        Expr::Int { .. }
        | Expr::Bool { .. }
        | Expr::Str { .. }
        | Expr::Float { .. }
        | Expr::Var { .. }
        | Expr::None { .. } => true,
    }
}

fn stmt_all_calls_inlinable(
    stmt: &Stmt,
    found: &HashMap<String, usize>,
    flint_fn_names: &HashSet<String>,
) -> bool {
    match stmt {
        Stmt::Assert { cond, message, .. } => {
            expr_all_calls_inlinable(cond, found, flint_fn_names)
                && expr_all_calls_inlinable(message, found, flint_fn_names)
        }
        Stmt::Use { .. } | Stmt::TypeAlias { .. } | Stmt::FnDecl { .. } => true,
        Stmt::Let { init, .. } => expr_all_calls_inlinable(init, found, flint_fn_names),
        Stmt::Return { value, .. } => {
            value
                .as_ref()
                .is_none_or(|v| expr_all_calls_inlinable(v, found, flint_fn_names))
        }
        Stmt::LetSome {
            init, otherwise, ..
        } => {
            expr_all_calls_inlinable(init, found, flint_fn_names)
                && otherwise.iter().all(|s| {
                    stmt_all_calls_inlinable(s, found, flint_fn_names)
                })
        }
        Stmt::For { from, to, body, .. } => {
            expr_all_calls_inlinable(from, found, flint_fn_names)
                && expr_all_calls_inlinable(to, found, flint_fn_names)
                && expr_all_calls_inlinable(body, found, flint_fn_names)
        }
        Stmt::While { cond, body, .. } => {
            expr_all_calls_inlinable(cond, found, flint_fn_names)
                && expr_all_calls_inlinable(body, found, flint_fn_names)
        }
        Stmt::Expr(expr) => expr_all_calls_inlinable(expr, found, flint_fn_names),
    }
}

fn expr_all_calls_inlinable(
    expr: &Expr,
    found: &HashMap<String, usize>,
    flint_fn_names: &HashSet<String>,
) -> bool {
    body_all_calls_inlinable(expr, found, flint_fn_names)
}

/// Collect every Flint function name declared anywhere in the program,
/// including functions nested inside other function bodies. Nested functions
/// are real Flint functions whose bodies must be emitted; calls to them must
/// not be treated as extern calls.
fn collect_all_fn_names(program: &Program) -> HashSet<String> {
    let mut names = HashSet::new();
    for stmt in &program.stmts {
        collect_fn_names_from_stmt(stmt, &mut names);
    }
    names
}

fn collect_fn_names_from_stmt(stmt: &Stmt, names: &mut HashSet<String>) {
    match stmt {
        Stmt::FnDecl { name, body, .. } => {
            names.insert(name.clone());
            collect_fn_names_from_expr(body, names);
        }
        Stmt::LetSome { otherwise, .. } => {
            for s in otherwise {
                collect_fn_names_from_stmt(s, names);
            }
        }
        Stmt::For { body, .. } => {
            collect_fn_names_from_expr(body, names);
        }
        Stmt::While { body, .. } => {
            collect_fn_names_from_expr(body, names);
        }
        _ => {}
    }
}

fn collect_fn_names_from_expr(expr: &Expr, names: &mut HashSet<String>) {
    match expr {
        Expr::Block { stmts, .. } => {
            for stmt in stmts {
                collect_fn_names_from_stmt(stmt, names);
            }
        }
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_fn_names_from_expr(cond, names);
            collect_fn_names_from_expr(then_branch, names);
            if let Some(else_branch) = else_branch {
                collect_fn_names_from_expr(else_branch, names);
            }
        }
        Expr::Some { value, .. } => {
            collect_fn_names_from_expr(value, names);
        }
        Expr::Match { subject, arms, .. } => {
            collect_fn_names_from_expr(subject, names);
            for arm in arms {
                collect_fn_names_from_expr(&arm.body, names);
            }
        }
        Expr::Unary { operand, .. } => {
            collect_fn_names_from_expr(operand, names);
        }
        Expr::Binary { lhs, rhs, .. } => {
            collect_fn_names_from_expr(lhs, names);
            collect_fn_names_from_expr(rhs, names);
        }
        Expr::Index { object, index, .. } => {
            collect_fn_names_from_expr(object, names);
            collect_fn_names_from_expr(index, names);
        }
        Expr::Array { elements, .. } => {
            for element in elements {
                collect_fn_names_from_expr(element, names);
            }
        }
        Expr::FieldAccess { object, .. } => {
            collect_fn_names_from_expr(object, names);
        }
        Expr::Record { fields, spread, .. } => {
            for field in fields {
                collect_fn_names_from_expr(&field.value, names);
            }
            if let Some(spread) = spread {
                collect_fn_names_from_expr(spread, names);
            }
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_fn_names_from_expr(arg, names);
            }
        }
        _ => {}
    }
}

/// The parameters, the return type, and the expression a function answers with.
///
/// Only a body of exactly one `return <expr>` qualifies. A body with any other
/// shape emits control flow of its own, and an inlined `return` would leave the
/// caller instead of answering it.
fn inline_body<'a>(
    inlinable: &HashMap<String, usize>,
    program: &'a Program,
    callee: &Expr,
) -> Option<(&'a [Param], Option<&'a TypeExpr>, &'a Expr)> {
    let Expr::Var { name, .. } = callee else {
        return None;
    };
    let index = *inlinable.get(name)?;
    let Stmt::FnDecl {
        params, ret, body, ..
    } = &program.stmts[index]
    else {
        return None;
    };
    Some((params, ret.as_ref(), &**body))
}

/// The expression a single-return body answers with, when it has that shape.
fn single_return_value(body: &Expr) -> Option<&Expr> {
    let Expr::Block { stmts, .. } = body else {
        return None;
    };
    match stmts.as_slice() {
        [Stmt::Return {
            value: Some(value), ..
        }] => Some(value),
        _ => None,
    }
}

fn need_expr(inlinable: &HashMap<String, usize>, program: &Program, expr: &Expr) -> usize {
    match expr {
        Expr::Int { .. }
        | Expr::Bool { .. }
        | Expr::Str { .. }
        | Expr::Float { .. }
        | Expr::Var { .. }
        | Expr::None { .. } => 0,
        // A None and a subject each wait in one word while an arm runs.
        // The subject runs first and its block waits in one word while the arms
        // run. The payload waits in another. Each arm runs above the word that
        // holds the block, because the present arm reads it a second time after
        // the absent arm has finished.
        Expr::Match { subject, arms, .. } => {
            let subj = need_expr(inlinable, program, subject);
            let absent = arms
                .first()
                .map_or(0, |a| need_expr(inlinable, program, &a.body));
            let present = arms
                .get(1)
                .map_or(0, |a| need_expr(inlinable, program, &a.body));
            (subj + 2).max(3 + present).max(subj + 2 + absent)
        }
        Expr::Unary { operand, .. } => need_expr(inlinable, program, operand),
        // A present option holds its block in one word and the payload in
        // another while the allocation runs.
        Expr::Some { value, .. } => 2 + need_expr(inlinable, program, value),

        // The left operand runs first and waits in one word, and the right
        // operand waits in the word above it, so two words are reserved even
        // when both operands are leaves. Reserving one made a call argument
        // write its second word onto the first local of the frame.
        Expr::Binary { lhs, rhs, .. } => 2
            .max(need_expr(inlinable, program, lhs))
            .max(1 + need_expr(inlinable, program, rhs)),
        // The block base waits in one word while the field values evaluate.
        // A spread's base evaluates one depth up with the fields, and its
        // scratch sits above the block word the same way theirs does, so it
        // is charged the same. Leaving it out undersized the frame by the
        // base's own need, which showed as a write below `%rsp`.
        Expr::Record { fields, spread, .. } => {
            let field_need = fields
                .iter()
                .map(|field| need_expr(inlinable, program, &field.value))
                .max()
                .unwrap_or(0);
            let spread_need = spread
                .as_deref()
                .map_or(0, |base| need_expr(inlinable, program, base));
            1 + field_need.max(spread_need)
        }
        // One block is built from its elements: the block pointer waits in one
        // word while each element evaluates, and the pair that carries the
        // block waits in another while the block fills.
        Expr::Array { elements, .. } => {
            2 + elements
                .iter()
                .map(|e| need_expr(inlinable, program, e))
                .max()
                .unwrap_or(0)
        }
        // An index parks the pair while its index evaluates, and the index
        // parks in a word of its own while the bounds check runs.
        Expr::Index { object, index, .. } => {
            1 + need_expr(inlinable, program, object).max(1 + need_expr(inlinable, program, index))
        }
        // Every argument parks in its own word before the registers load.
        Expr::Call { callee, args, .. } => {
            // An inlined body runs where the call would have, so the words it
            // needs are the words the call reserves. A callee that stays a call
            // needs only its own name resolved.
            let callee_need = inline_body(inlinable, program, callee)
                .map(|(_, _, body)| need_expr(inlinable, program, body))
                .unwrap_or_else(|| need_expr(inlinable, program, callee));
            let mut need = args.len() + callee_need;
            for arg in args {
                need = need.max(args.len() + need_expr(inlinable, program, arg));
            }
            // The two keyed calls carry one word the program did not write: the
            // byte offset of the key inside an element. The word parks just past
            // the arguments, so the reservation has to reach it, or it lands on
            // a local the body still needs.
            if keyed_call(callee) {
                need += 1;
            }
            need
        }
        Expr::FieldAccess { object, .. } => need_expr(inlinable, program, object),
        Expr::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => need_expr(inlinable, program, cond)
            .max(need_expr(inlinable, program, then_branch))
            .max(
                else_branch
                    .as_deref()
                    .map_or(0, |e| need_expr(inlinable, program, e)),
            ),
        Expr::Block { stmts, .. } => need_block(inlinable, program, stmts),
    }
}

fn need_block(inlinable: &HashMap<String, usize>, program: &Program, stmts: &[Stmt]) -> usize {
    stmts
        .iter()
        .map(|stmt| match stmt {
            Stmt::Let { init, .. } => need_expr(inlinable, program, init),
            Stmt::Return { value, .. } => value
                .as_ref()
                .map_or(0, |v| need_expr(inlinable, program, v)),
            Stmt::Expr(expr) => need_expr(inlinable, program, expr),
            // The condition runs one depth up from the word the message
            // waits in, so it is charged a word more than its own need.
            Stmt::Assert { cond, message, .. } => {
                need_expr(inlinable, program, message)
                    .max(1 + need_expr(inlinable, program, cond))
            }
            Stmt::Use { .. } => 0,
            Stmt::TypeAlias { .. } => 0,
            // A nested function is emitted with a frame of its own.
            Stmt::FnDecl { .. } => 0,
            // The limit waits in one word, the cursor waits in the word above
            // it, and the body runs above the cursor, so the body has to be
            // counted from two words up. Counting the cursor alone left the
            // frame one word short of the body's own scratch, and the body
            // wrote onto the first local of the frame.
            // The lower bound runs at this depth and the upper one one depth
            // up, so the upper one is charged a word more. The lower one is
            // charged only its own need; charging it one more over-allocated
            // every loop by a word.
            Stmt::For { from, to, body, .. } => need_expr(inlinable, program, from)
                .max(1 + need_expr(inlinable, program, to))
                .max(2 + need_expr(inlinable, program, body)),
            // Nothing parks between passes: the limit has no slot because the
            // condition is read fresh each pass, and the counter has no slot
            // because a while counts nothing. The condition evaluates into the
            // word at the loop's own depth, and the body runs one word above
            // it, so one word of headroom keeps the body's scratch off the
            // frame's first local.
            Stmt::While { cond, body, .. } => 1
                .max(need_expr(inlinable, program, cond))
                .max(1 + need_expr(inlinable, program, body)),
            // The option waits in one word, and the else block runs above it.
            // The initializer runs one depth up from the word the option
            // waits in, so it is charged a word more than its own need.
            Stmt::LetSome {
                init, otherwise, ..
            } => 1
                .max(1 + need_expr(inlinable, program, init))
                .max(1 + need_block(inlinable, program, otherwise)),
        })
        .max()
        .unwrap_or(0)
}

/// Whether a type names a record, whether inline or through a declaration.
///
/// A declaration holds its own name at the position the program has not
/// reached yet, so the kind of a field is the kind of the body it declared.
/// Nothing here needs the alias table, because the declaration carries its own
/// body.
fn names_record(ty: &Type) -> bool {
    ty.unaliased().fields().is_some()
}

/// The binding a name holds, looking through the scope stack from the inside.
fn lookup_in(scopes: &[HashMap<String, Binding>], name: &str) -> Option<Binding> {
    scopes
        .iter()
        .rev()
        .find_map(|scope| scope.get(name).cloned())
        .or_else(|| bridge_of(name))
}

/// The type a bridge entry spells, read as a type expression.
///
/// Most entries name a builtin shape, and two name one the plain name grammar
/// cannot spell. Reading them as source keeps one spelling for one type, so a
/// block of strings spells the same in a table entry as it spells in a program.
/// Resolve a type expression without recording anything.
fn resolve_pure_free(ty: &TypeExpr, aliases: &HashMap<String, Type>) -> Type {
    match ty {
        TypeExpr::Array { inner, .. } => Type::Array(Box::new(resolve_pure_free(inner, aliases))),
        TypeExpr::Option { inner, .. } => Type::Option(Box::new(resolve_pure_free(inner, aliases))),
        TypeExpr::Transient { inner, .. } => {
            Type::Transient(Box::new(resolve_pure_free(inner, aliases)))
        }
        TypeExpr::Name { name, .. } => match builtin_type(name) {
            Some(builtin) => builtin,
            None => aliases.get(name).cloned().unwrap_or(Type::Never),
        },
        TypeExpr::Record { fields, .. } => {
            let resolved: Vec<RecordField> = fields
                .iter()
                .map(|field| RecordField {
                    name: field.name.clone(),
                    ty: resolve_pure_free(&field.ty, aliases),
                })
                .collect();
            record_type(resolved)
        }
        TypeExpr::Fn { params, ret, .. } => {
            let params_ty: Vec<Type> = params
                .iter()
                .map(|param| resolve_pure_free(&param.ty, aliases))
                .collect();
            let ret_ty = match ret {
                Some(ret) => resolve_pure_free(ret, aliases),
                None => Type::Unit,
            };
            Type::function(params_ty, ret_ty)
        }
    }
}

fn bridge_type_free(text: &str, aliases: &HashMap<String, Type>) -> Type {
    if let Some(found) = builtin_type(text) {
        return found;
    }
    // A block nothing reads an element from, so any block satisfies it.
    if text == "block" {
        return Type::Array(Box::new(Type::Never));
    }
    let Ok(program) = flint_syntax::parse_source(&format!("type __bridge = {text};")) else {
        return Type::Unit;
    };
    let Some(Stmt::TypeAlias { ty, .. }) = program.stmts.first() else {
        return Type::Unit;
    };
    resolve_pure_free(ty, aliases)
}

/// The type a builtin type name spells, or nothing when the name is not one.
fn builtin_type(name: &str) -> Option<Type> {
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

/// The bridge, built once, so a program may call a runtime symbol without
/// writing the declaration out.
///
/// The walk that infers a call's type is a free function and a table cannot
/// hold a borrow of the emitter that is still being built, so the bindings live
/// in a static instead. The entry types carry no alias, because an alias a
/// program writes cannot name a runtime symbol's shape.
static BRIDGE_SCOPE: std::sync::LazyLock<HashMap<String, Binding>> =
    std::sync::LazyLock::new(|| {
        let aliases = HashMap::new();
        BRIDGE
            .iter()
            .map(|(symbol, bridge)| {
                let params_ty: Vec<Type> = bridge
                    .params
                    .iter()
                    .map(|name| bridge_type_free(name, &aliases))
                    .collect();
                let ret_ty = bridge_type_free(bridge.ret, &aliases);
                (
                    symbol.to_string(),
                    Binding::Extern {
                        name: symbol.to_string(),
                        ty: Type::function(params_ty, ret_ty),
                        string_params: string_params(bridge.params),
                    },
                )
            })
            .collect()
    });

/// A name no scope holds, which a runtime symbol answers with the signature the
/// bridge table carries.
fn bridge_of(name: &str) -> Option<Binding> {
    BRIDGE_SCOPE.get(name).cloned()
}

/// The parameter types and the return type a callee names, in a scope stack.
fn signature_in(scopes: &[HashMap<String, Binding>], callee: &Expr) -> Option<(Vec<Type>, Type)> {
    let Expr::Var { name, .. } = callee else {
        return None;
    };
    function_type(lookup_in(scopes, name)?)
}

impl Binding {
    /// The type a binding carries, when it carries one.
    fn ty(&self) -> Option<&Type> {
        match self {
            Binding::Local { ty, .. } | Binding::Global { ty, .. } | Binding::Fn { ty, .. } => {
                Some(ty)
            }
            Binding::Extern { ty, .. } => Some(ty),
        }
    }
}

/// The parameter types and the return type of a binding, when it holds a
/// function.
fn function_type(binding: Binding) -> Option<(Vec<Type>, Type)> {
    match binding {
        Binding::Fn { ty, .. } | Binding::Extern { ty, .. } => match ty {
            Type::Fn(params, ret) => Some((params, *ret)),
            _ => None,
        },
        Binding::Local { ty, .. } | Binding::Global { ty, .. } => match ty {
            Type::Fn(params, ret) => Some((params, *ret)),
            _ => None,
        },
    }
}

/// True when a value of this type is more than one word, so comparing it as a
/// word would compare addresses.
fn is_aggregate(ty: &Type) -> bool {
    // A block is an aggregate too, so comparing one against an int is refused
    // rather than comparing two addresses as numbers. An accumulator is a
    // pointer to a cell of more than one word, so it is the same lie one word
    // smaller.
    matches!(
        ty,
        Type::Record(_) | Type::Option(_) | Type::Array(_) | Type::Transient(_)
    )
}

impl Emitter<'_> {
    /// Walk a statement list and return the type of its value.
    fn stmts(&mut self, stmts: &[Stmt], depth: usize) -> Type {
        let mut last = Type::Unit;
        for (index, stmt) in stmts.iter().enumerate() {
            let is_last = index + 1 == stmts.len();
            match stmt {
                Stmt::LetSome {
                    name,
                    init,
                    otherwise,
                    pos,
                } => {
                    // The option waits in one word, the tag decides the path,
                    // and the payload is bound in a slot of its own. The absent
                    // path never writes that slot, which is why the else block
                    // has to leave.
                    let held = self.temp_slot(depth);
                    let _ = self.expr(init, None, depth + 1);
                    self.line(&format!("movq %rax, {held}"));
                    let present = self.label("letsome");
                    let absent = self.label("letnone");
                    self.line(&format!("movq {held}, %rax"));
                    self.line("movq 0(%rax), %rax");
                    self.line("movq $1, %rcx");
                    self.line("cmpq %rcx, %rax");
                    self.line(&format!("je {present}"));
                    self.line(&format!("jmp {absent}"));
                    self.line(&format!("{present}:"));
                    self.line(&format!("movq {held}, %rax"));
                    self.line("movq 8(%rax), %rax");
                    self.slots += 1;
                    let slot = self.slots - 1;
                    let address = self.local_slot(slot);
                    let offset = self.local_offset(slot);
                    self.line(&format!("movq %rax, {address}"));
                    let bound = match self.infer(init) {
                        Type::Option(payload) => (*payload).clone(),
                        other => other,
                    };
                    self.declare(
                        name,
                        Binding::Local {
                            frames: 0,
                            offset,
                            ty: bound,
                        },
                        *pos,
                    );
                    let done = self.label("letsomeend");
                    self.line(&format!("jmp {done}"));
                    self.line(&format!("{absent}:"));
                    let _ = self.stmts(otherwise, depth + 1);
                    self.line(&format!("{done}:"));
                    last = Type::Unit;
                    continue;
                }
                Stmt::Let {
                    name,
                    ty,
                    init,
                    pos,
                    ..
                } => {
                    let want = ty.as_ref().map(|ty| self.resolve(ty, true));
                    let got = self.expr(init, want.as_ref(), depth);
                    let bound = want.clone().unwrap_or(got);
                    // A binding the top level makes lives in a slot of its
                    // own, because a function may read it and no frame chain
                    // reaches the frame that held it.
                    if self.frames.len() == 1 {
                        let symbol = format!("flint_g_{}", self.global_count);
                        self.global_count += 1;
                        self.globals_text
                            .push_str(&format!("{symbol}:\n    .quad 0\n"));
                        self.line(&format!("movq %rax, {symbol}(%rip)"));
                        self.declare(name, Binding::Global { symbol, ty: bound }, *pos);
                        last = Type::Unit;
                        continue;
                    }
                    self.slots += 1;
                    let slot = self.slots - 1;
                    let address = self.local_slot(slot);
                    let offset = self.local_offset(slot);
                    self.line(&format!("movq %rax, {address}"));
                    self.declare(
                        name,
                        Binding::Local {
                            frames: 0,
                            offset,
                            ty: bound,
                        },
                        *pos,
                    );
                    last = Type::Unit;
                }
                Stmt::Use { .. } => {}
                Stmt::TypeAlias { name, ty, .. } => {
                    // Pass one recorded this alias quietly, and the statement
                    // reports what its type expression gets wrong.
                    let resolved = self.resolve(ty, true);
                    self.aliases.insert(name.clone(), resolved);
                }
                Stmt::FnDecl { pos, .. } => {
                    self.register_once(stmt, *pos);
                    self.emit_function(stmt);
                    last = Type::Unit;
                }
                Stmt::Assert { cond, message, .. } => {
                    // A message is written down before the condition, so it
                    // does not have to be recomputed when the condition fails.
                    let message_ty = self.expr(message, None, depth);
                    let slot = self.temp_slot(depth);
                    self.line(&format!("movq %rax, {slot}"));
                    let cond_ty = self.expr(cond, None, depth + 1);
                    let _ = cond_ty;
                    let _ = message_ty;
                    // A condition that does not hold answers with zero, so the
                    // branch runs only on a failure.
                    let passed = self.label("assertok");
                    self.line("testq %rax, %rax");
                    self.line(&format!("jnz {passed}"));
                    self.line(&format!("movq {slot}, %r11"));
                    self.line("movq (%r11), %rdi");
                    self.line(&format!("movq {slot}, %r11"));
                    self.line("movq 8(%r11), %rsi");
                    self.line("call flint_rt_assert_failed");
                    self.line(&format!("{passed}:"));
                    last = Type::Unit;
                    if is_last {
                        return last;
                    }
                }
                Stmt::Return { value, pos } => {
                    // A returned value is built against the function's own
                    // return type, which is what tells a record spread which
                    // layout to lay its fields out in.
                    let want = self.writing_ret.clone();
                    match value {
                        Some(value) => {
                            let _ = self.expr(value, want.as_ref(), depth);
                        }
                        // A unit answer is the word the language already uses
                        // for it, and a caller of a unit function never reads it.
                        None => self.line("xorl %eax, %eax"),
                    }
                    let _ = pos;
                    // Inside an inlined body a return answers the call, not the
                    // function the body was written into, so it jumps to the end
                    // of the inlined region with its value in `%rax` instead of
                    // tearing down a frame that is still in use.
                    if let Some(end) = self.inline_end.clone() {
                        self.line(&format!("jmp {end}"));
                    } else {
                        // The frame given back and the saved register read back
                        // into it, in the order the prologue built them.
                        let frame = self.frame;
                        if self.frame_chain {
                            self.line("leave");
                        } else if self.parks_approved {
                            self.line(&format!(
                                "addq ${}, %rsp",
                                frame + 2 * WORD
                            ));
                        } else {
                            self.line(&format!("addq ${}, %rsp", frame + WORD));
                        }
                        if self.parks_approved {
                            self.line("popq %r15");
                        }
                        self.line("ret");
                    }
                    last = Type::Never;
                    if is_last {
                        return last;
                    }
                }
                Stmt::For {
                    name,
                    from,
                    to,
                    body,
                    ..
                } => {
                    // Loop unrolling for small fixed-count for loops
                    // (trip count ≤ 8). When both bounds are constant
                    // integers, emit the body once per iteration with the
                    // counter stored directly, avoiding the compare, branch,
                    // and increment instructions entirely.
                    let unroll = match (&**from, &**to) {
                        (Expr::Int { value: from_val, .. }, Expr::Int { value: to_val, .. }) => {
                            let trip = to_val - from_val;
                            trip > 0 && trip <= 8
                        }
                        _ => false,
                    };

                    if unroll {
                        match (&**from, &**to) {
                            (Expr::Int { value: from_val, .. }, Expr::Int { value: to_val, .. }) => {
                                let cursor = self.temp_slot(depth);
                                for i in *from_val..*to_val {
                                    self.line(&format!("movq ${i}, {cursor}"));
                                    self.scopes.push(HashMap::new());
                                    let cursor_offset = self.temp_offset(depth);
                                    self.scopes.last_mut().expect("a scope is open").insert(
                                        name.clone(),
                                        Binding::Local {
                                            frames: 0,
                                            offset: cursor_offset,
                                            ty: Type::Int,
                                        },
                                    );
                                    let _ = self.expr(body, None, depth + 2);
                                    self.scopes.pop();
                                }
                            }
                            _ => unreachable!(),
                        }
                        last = Type::Unit;
                    } else {
                        // Both bounds are read once, before the loop starts, in the
                        // order they are written: the lower bound first. Nothing
                        // the body does can change them, because the language has no
                        // assignment, so one read is enough.
                        //
                        // The lower bound used to be read second, because the limit
                        // wanted its word before the cursor wanted one and the walk
                        // allocates words as it goes. That leaked the allocation
                        // order into the language: a program whose bounds print
                        // printed the upper one first, which no rule anywhere said.
                        //
                        // Each bound reads at its own depth so that the word the
                        // first one parks in is not a word the second one writes:
                        // the lower bound parks in the word below its depth, and the
                        // upper bound reads a depth lower and touches only words
                        // below that one.
                        let _ = self.expr(from, None, depth);
                        let cursor = self.temp_slot(depth);
                        self.line(&format!("movq %rax, {cursor}"));
                        let _ = self.expr(to, None, depth + 1);
                        let limit = self.temp_slot(depth + 1);
                        self.line(&format!("movq %rax, {limit}"));

                        let start = self.label("loop");
                        let done = self.label("loopend");
                        self.line(&format!("{start}:"));
                        self.line(&format!("movq {cursor}, %rax"));
                        self.line(&format!("movq {limit}, %rcx"));
                        self.line("cmpq %rcx, %rax");
                        self.line(&format!("jge {done}"));

                        // The counter is read-only inside the body, so it is bound
                        // to the cursor slot rather than to a slot of its own.
                        //
                        // It is bound in the scope the loop just pushed, and not in
                        // the outermost one: a `let i` before the loop lives in an
                        // inner scope, and a binding in an outer one loses every
                        // lookup to it, so the body read the `let` and the counter
                        // was a word nothing could name. `let i = 5; for i in 0..3
                        // { print(i) }` printed 5,5,5 and the program believed it.
                        self.scopes.push(HashMap::new());
                        let cursor_offset = self.temp_offset(depth);
                        self.scopes.last_mut().expect("a scope is open").insert(
                            name.clone(),
                            Binding::Local {
                                frames: 0,
                                offset: cursor_offset,
                                ty: Type::Int,
                            },
                        );
                        let _ = self.expr(body, None, depth + 2);
                        self.scopes.pop();

                        // The counter moves by one, and the loop tests it again. No
                        // recursion, so the stack does not grow with the count.
                        self.line(&format!("movq {cursor}, %rax"));
                        self.line("incq %rax");
                        self.line(&format!("movq %rax, {cursor}"));
                        self.line(&format!("jmp {start}"));
                        self.line(&format!("{done}:"));
                        last = Type::Unit;
                    }
                }
                Stmt::While { cond, body, .. } => {
                    // The condition is read once per pass and tested at the
                    // top, so a pass whose condition no longer holds never
                    // runs the body. Nothing carries across passes: no limit
                    // waits in a word and no cursor does, because a while
                    // bounds nothing and counts nothing.
                    let start = self.label("loop");
                    let done = self.label("loopend");
                    self.line(&format!("{start}:"));
                    let _ = self.expr(cond, None, depth);
                    // A condition that does not hold answers with zero, so the
                    // branch runs only on a condition that failed.
                    self.line("testq %rax, %rax");
                    self.line(&format!("jz {done}"));
                    let _ = self.expr(body, None, depth + 1);
                    // One pass has played out, so the condition is read again.
                    // No recursion, so the stack does not grow with the passes.
                    self.line(&format!("jmp {start}"));
                    self.line(&format!("{done}:"));
                    last = Type::Unit;
                }
                Stmt::Expr(expr) => {
                    last = self.expr(expr, None, depth);
                }
            }
        }
        last
    }

    /// A block is a new scope, and the functions it declares are visible to
    /// every statement in it, so they are bound before any statement runs.
    fn block(&mut self, stmts: &[Stmt], depth: usize) -> Type {
        self.scopes.push(HashMap::new());
        self.frames.push(*self.frames.last().unwrap_or(&0));
        for stmt in stmts {
            if let Stmt::FnDecl { .. } = stmt {
                self.bind_declared(stmt);
            }
        }
        let ty = self.stmts(stmts, depth);
        self.scopes.pop();
        self.frames.pop();
        ty
    }

    /// Bind one declared function and record what its body needs.
    ///
    /// An empty body declares a runtime symbol rather than defining a function,
    /// so the emitter writes no body and a call becomes a call into the bridge.
    /// A declaration is filed by the position of its statement, which is the
    /// only name two declarations in one scope cannot share.
    fn bind_declared(&mut self, stmt: &Stmt) {
        let Stmt::FnDecl {
            name, pos, body, ..
        } = stmt
        else {
            return;
        };
        let empty = matches!(&**body, Expr::Block { stmts, .. } if stmts.is_empty());
        if empty {
            if let Some((symbol, bridge)) = BRIDGE.iter().find(|(symbol, _)| symbol == name) {
                let params_ty: Vec<Type> = bridge
                    .params
                    .iter()
                    .map(|name| bridge_type_free(name, &self.aliases))
                    .collect();
                let ret_ty = bridge_type_free(bridge.ret, &self.aliases);
                let string_positions = string_params(bridge.params);
                self.declare(
                    name,
                    Binding::Extern {
                        name: symbol.to_string(),
                        ty: Type::function(params_ty, ret_ty),
                        string_params: string_positions,
                    },
                    *pos,
                );
            }
            return;
        }
        let symbol = self.fresh_symbol(name);
        let ty = self.signature_type(stmt);
        self.declare(name, Binding::Fn { symbol, ty }, *pos);
    }

    /// Bind one declared function and file what its body needs.
    fn register_function(&mut self, stmt: &Stmt) {
        let Stmt::FnDecl {
            name,
            params,
            ret,
            body,
            pos,
        } = stmt
        else {
            return;
        };
        if matches!(&**body, Expr::Block { stmts, .. } if stmts.is_empty()) {
            if !BRIDGE.iter().any(|(symbol, _)| symbol == name) {
                self.error(
                    CodegenCode::UnknownBridge,
                    *pos,
                    format!("`{name}` has no body, and the runtime bridge defines no such symbol"),
                );
            }
            return;
        }
        if params.len() > ARG_REGS.len() {
            self.error(
                CodegenCode::TooManyParameters,
                *pos,
                format!(
                    "`{name}` takes {} parameters, and six registers carry them",
                    params.len()
                ),
            );
            return;
        }
        // A function no statement names is reachable by nothing, so writing its
        // body only spends memory. `main` is the one name the generated entry
        // point calls whatever the program says.
        if !self.used.contains(name) && name != "main" {
            return;
        }
        let symbol = self.fresh_symbol(name);
        self.declared.push(Declaration {
            key: pos.offset,
            pos: *pos,
            symbol,
            name: name.clone(),
            params: params.clone(),
            ret: ret.clone(),
            body: (**body).clone(),
            scopes: self.scopes.clone(),
            frames: self.frames.clone(),
        });
    }

    /// Register a declaration the hoist of its block did not register.
    ///
    /// A top-level function is bound in pass one so a function may call one
    /// declared later, and it is filed here, where the `let` bindings its body
    /// reads already stand.
    fn register_once(&mut self, stmt: &Stmt, pos: Pos) {
        if !self.declared.iter().any(|decl| decl.key == pos.offset) {
            self.bind_declared(stmt);
            self.register_function(stmt);
        }
    }

    /// A symbol no other declaration uses yet.
    fn fresh_symbol(&self, name: &str) -> String {
        let reserved = matches!(name, "flint_main" | "_start" | "memset")
            || name.starts_with("flint_rt_")
            || name.starts_with('.');
        let plain = !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        let taken = |candidate: &str| self.declared.iter().any(|decl| decl.symbol == candidate);
        if !reserved && plain && !taken(name) {
            return name.to_string();
        }
        let mut index = self.declared.len();
        loop {
            let candidate = format!("flint_fn_{index}");
            if !taken(&candidate) {
                return candidate;
            }
            index += 1;
        }
    }

    /// Write out the body of one declared function, if it has one.
    fn emit_function(&mut self, stmt: &Stmt) {
        let Stmt::FnDecl { pos, .. } = stmt else {
            return;
        };
        let Some(index) = self.declared.iter().position(|decl| decl.key == pos.offset) else {
            return;
        };
        let declaration = self.declared.swap_remove(index);
        self.write_declaration(declaration);
    }

    fn write_declaration(&mut self, declaration: Declaration) {
        let outer = std::mem::take(&mut self.scopes);
        let outer_frames = std::mem::take(&mut self.frames);
        let outer_slots = self.slots;
        let outer_temps = self.temps;
        let outer_frame = self.frame;
        let outer_out = std::mem::take(&mut self.out);
        // A register this body parks is not a register the body that contains it
        // parked, so both ends of the nesting are its own.
        let outer_parks = self.parks;
        let outer_parks_used = self.parks_used;
        let outer_parks_approved = self.parks_approved;

        // The body sees the enclosing scopes one frame further up, because the
        // `push rbp` it runs adds a link to the chain.
        let mut scopes: Vec<HashMap<String, Binding>> = declaration
            .scopes
            .iter()
            .map(|scope| scope.iter().map(|(k, v)| (k.clone(), v.lift())).collect())
            .collect();
        scopes.push(HashMap::new());
        let mut frames: Vec<usize> = declaration.frames.iter().map(|depth| depth + 1).collect();
        frames.push(0);

        let params_ty: Vec<Type> = declaration
            .params
            .iter()
            .map(|param| self.resolve(&param.ty, false))
            .collect();
        let ret_ty = match &declaration.ret {
            Some(ret) => self.resolve(ret, false),
            None => Type::Unit,
        };
        self.writing_ret = Some(ret_ty.clone());
        self.scopes = scopes;
        self.frames = frames;
        // The scratch words come first, because the parameters take their
        // offsets from the count of scratch words the body needs.
        self.temps = need_expr(&self.inlinable, self.program, &declaration.body);
        self.frame_chain = program_needs_frame_chain(self.program);
        self.slots = declaration.params.len();
        let (frame, _parks, parks_approved) = self
            .measure_frame(&declaration.body, Some(&ret_ty), Some(&declaration.name));
        self.frame = frame;
        // The register is parked afresh in this body: the walk that measured the
        // frame may have parked in one, and this body is a different one. The
        // answer the measuring walk gave is the one the real walk repeats, and
        // it is installed before the body is written so a return that runs
        // before the first park gives the register back all the same.
        self.parks = 0;
        // parks_used starts false for the real emission; it becomes true only
        // if parking actually happens, which requires parks_approved.
        self.parks_used = false;
        self.parks_approved = parks_approved;
        self.slots = 0;
        for (param, ty) in declaration.params.iter().zip(params_ty.iter()) {
            let slot = self.slots;
            self.slots += 1;
            let offset = self.local_offset(slot);
            if let Some(text) = &param.name {
                self.scopes
                    .last_mut()
                    .expect("the function has a scope")
                    .insert(
                        text.clone(),
                        Binding::Local {
                            frames: 0,
                            offset,
                            ty: ty.clone(),
                        },
                    );
            }
        }
        let ty = self.expr(&declaration.body, Some(&ret_ty), 0);
        // A nested declaration emitted its own frame while the body ran, and
        // this frame is the one the prologue and the epilogue name.
        self.frame = frame;
        if !Type::assignable(&ty, &ret_ty) {
            // The checker refuses this program first, so this only records why
            // the shape is wrong.
            self.error(
                CodegenCode::UnknownTypeName,
                declaration.pos,
                format!(
                    "the body of `{}` is {ty}, and the declaration says {ret_ty}",
                    declaration.name
                ),
            );
        }
        let body = std::mem::replace(&mut self.out, outer_out);

        self.text.push_str("    .globl ");
        self.text.push_str(&declaration.symbol);
        self.text.push('\n');
        self.text.push_str(&declaration.symbol);
        self.text.push_str(":\n");
        self.prologue(declaration.params.len(), body);

        self.scopes = outer;
        self.frames = outer_frames;
        self.slots = outer_slots;
        self.temps = outer_temps;
        self.parks = outer_parks;
        self.parks_used = outer_parks_used;
        self.parks_approved = outer_parks_approved;
        // The declaration that follows this one runs in the frame of whichever
        // function encloses it, which is the frame that was installed when this
        // one began, not the frame this one built.
        self.frame = outer_frame;
    }

    fn declare(&mut self, name: &str, binding: Binding, pos: Pos) {
        let _ = pos;
        self.scopes
            .last_mut()
            .expect("a scope is open")
            .insert(name.to_string(), binding);
    }

    /// Lower one expression and leave its value in `rax`.
    fn expr(&mut self, expr: &Expr, want: Option<&Type>, depth: usize) -> Type {
        match expr {
            Expr::Int { value, .. } => {
                self.line(&format!("movq ${value}, %rax"));
                Type::Int
            }
            Expr::Float { text, pos } => {
                // A value is one word, so a float is its sixty-four bits in a
                // register and the bits are written into read-only memory.
                let bits = match parse_float_bits(text) {
                    Some(found) => found,
                    None => {
                        self.error(
                            CodegenCode::UnknownName,
                            *pos,
                            format!("`{text}` is not a number this language holds"),
                        );
                        return Type::Never;
                    }
                };
                let label = self.float_pair(bits);
                self.line(&format!("movq {label}(%rip), %rax"));
                Type::Float
            }
            Expr::None { .. } => {
                // An absent option is a two-word block whose tag is zero and
                // whose payload is zero. Nothing ever reads that payload, so
                // zero is the only value that is safe to put there.
                let block = self.temp_slot(depth);
                self.line("movl $16, %edi");
                self.line("movl $8, %esi");
                self.line("call flint_rt_alloc");
                self.line("testq %rax, %rax");
                let oom = self.label("optnoneoom");
                let done = self.label("optnonedone");
                self.line(&format!("jz {oom}"));
                self.line(&format!("movq %rax, {block}"));
                self.line("xorq %rax, %rax");
                self.line(&format!("movq {block}, %rcx"));
                self.line("movq %rax, 0(%rcx)");
                self.line("movq %rax, 8(%rcx)");
                self.line(&format!("movq {block}, %rax"));
                self.line(&format!("jmp {done}"));
                self.line(&format!("{oom}:"));
                self.line("call flint_rt_out_of_memory");
                self.line(&format!("{done}:"));
                Type::Option(Box::new(Type::Never))
            }
            Expr::Some { value, .. } => {
                // A present option holds the payload in its second word. The
                // payload is evaluated first and parked, because the allocation
                // that follows clobbers the register it would be in.
                let payload = self.temp_slot(depth + 1);
                let inner = self.expr(value, None, depth + 2);
                self.line(&format!("movq %rax, {payload}"));
                let block = self.temp_slot(depth);
                self.line("movl $16, %edi");
                self.line("movl $8, %esi");
                self.line("call flint_rt_alloc");
                self.line("testq %rax, %rax");
                let oom = self.label("optsomeoom");
                let done = self.label("optsomedone");
                self.line(&format!("jz {oom}"));
                self.line(&format!("movq %rax, {block}"));
                self.line("movq $1, %rax");
                self.line(&format!("movq {block}, %rcx"));
                self.line("movq %rax, 0(%rcx)");
                self.line(&format!("movq {payload}, %rax"));
                self.line(&format!("movq {block}, %rcx"));
                self.line("movq %rax, 8(%rcx)");
                self.line(&format!("movq {block}, %rax"));
                self.line(&format!("jmp {done}"));
                self.line(&format!("{oom}:"));
                self.line("call flint_rt_out_of_memory");
                self.line(&format!("{done}:"));
                Type::Option(Box::new(inner))
            }
            Expr::Match { subject, arms, pos } => {
                // The tag decides the arm, and the payload is bound only in the
                // present arm, so a body that reads it in the absent arm never
                // compiles.
                // The subject runs at this depth, and its block waits in the
                // word just past the words the subject itself used. An arm runs
                // above that word, so the present arm can read the block a
                // second time after the absent arm has finished with it.
                //
                // The arms are found by their kind rather than by their place,
                // because the order they are written in is not part of the
                // language: a match with the present arm first is the same
                // match. The checker refuses a match that does not have one arm
                // of each kind, and this refuses one too rather than reaching
                // for an arm that is not there.
                let absent = arms.iter().find(|arm| arm.binding.is_empty());
                let present = arms.iter().find(|arm| !arm.binding.is_empty());
                let (Some(absent), Some(present)) = (absent, present) else {
                    self.error(
                        CodegenCode::UnknownName,
                        *pos,
                        "a match needs one absent arm and one present arm".to_string(),
                    );
                    return Type::Never;
                };
                let subject_need = need_expr(&self.inlinable, self.program, subject);
                let slot = self.temp_slot(depth + subject_need);
                let _ = self.expr(subject, None, depth);
                self.line(&format!("movq %rax, {slot}"));
                self.line(&format!("movq {slot}, %rax"));
                self.line("movq 0(%rax), %rax");
                self.line("movq $1, %rcx");
                self.line("cmpq %rcx, %rax");

                let present_label = self.label("matchsome");
                let done = self.label("matchend");
                self.line(&format!("je {present_label}"));
                // A tag of one means a value is present, so the present arm
                // runs when the comparison matches and the fall-through is the
                // absent arm.
                // The absent arm runs with no binding in scope.
                let mut keep = self.scopes.clone();
                keep.push(HashMap::new());
                let outer0 = std::mem::replace(&mut self.scopes, keep);
                let absent_ty = self.expr(&absent.body, None, depth + subject_need + 1);
                self.scopes = outer0;
                self.line(&format!("jmp {done}"));
                self.line(&format!("{present_label}:"));
                let mut scopes = self.scopes.clone();
                scopes.push(HashMap::new());
                let outer = std::mem::replace(&mut self.scopes, scopes);
                let inner = match self.infer_in_match(subject) {
                    Type::Option(inner) => *inner,
                    _ => Type::Never,
                };
                let payload_slot = self.temp_slot(depth + 1);
                self.line(&format!("movq {slot}, %rax"));
                self.line("movq 8(%rax), %rax");
                self.line(&format!("movq %rax, {payload_slot}"));
                let binding = Binding::Local {
                    frames: 0,
                    offset: self.temp_offset(depth + 1),
                    ty: inner,
                };
                let name = present.binding.clone();
                self.scopes
                    .last_mut()
                    .expect("a scope is open")
                    .insert(name, binding);
                let present_ty = self.expr(&present.body, None, depth + 2);
                self.scopes = outer;
                self.line(&format!("{done}:"));
                // The match answers what its arms answer, exactly as an `if`
                // does: one arm holding `never` leaves the other's type, two
                // arms of one type answer it, and two arms that disagree leave
                // `never` for whoever reads the value to refuse.
                match (absent_ty, present_ty) {
                    (absent, Type::Never) => absent,
                    (Type::Never, present) => present,
                    (absent, present) if absent == present => absent,
                    _ => Type::Never,
                }
            }
            Expr::Bool { value, .. } => {
                self.line(&format!("movq ${}, %rax", i64::from(*value)));
                Type::Bool
            }
            Expr::Str { value, .. } => {
                let label = self.string_pair(value);
                self.line(&format!("leaq {label}(%rip), %rax"));
                Type::Str
            }
            Expr::Var { name, pos } => match self.lookup(name) {
                Some(Binding::Local { frames, offset, ty }) => {
                    self.load_local(frames, offset);
                    ty
                }
                Some(Binding::Global { symbol, ty }) => {
                    self.line(&format!("movq {symbol}(%rip), %rax"));
                    ty
                }
                Some(Binding::Fn { symbol, ty }) => {
                    self.line(&format!("leaq {symbol}(%rip), %rax"));
                    ty
                }
                Some(Binding::Extern { name, .. }) => {
                    self.line(&format!("leaq {name}(%rip), %rax"));
                    Type::Never
                }
                None => {
                    self.error(
                        CodegenCode::UnknownName,
                        *pos,
                        format!("`{name}` is not declared"),
                    );
                    Type::Never
                }
            },
            Expr::Unary { op, operand, .. } => {
                let operand_ty = self.expr(operand, None, depth);
                // A negation answers with the same type it reads, so a float
                // negates a float and the sign bit flips in the runtime.
                if matches!(op, UnOp::Neg) && operand_ty == Type::Float {
                    // Check for NaN operand (exponent all 1s).
                    let trap_nan = self.label("float_neg_nan");
                    let trap_neg = self.label("float_neg_trap");
                    let done = self.label("float_neg_done");
                    self.line("movq %rax, %rcx");
                    self.line("shrq $52, %rcx");
                    self.line("andq $0x7ff, %rcx");
                    self.line("cmpq $0x7ff, %rcx");
                    self.line(&format!("je {trap_nan}"));
                    // Flip the sign bit.
                    self.line("movabsq $0x8000000000000000, %rdx");
                    self.line("xorq %rdx, %rax");
                    // Reject negative zero and non-finite results.
                    self.line("movq %rax, %rcx");
                    self.line("shrq $52, %rcx");
                    self.line("andq $0x7ff, %rcx");
                    self.line("cmpq $0x7ff, %rcx");
                    self.line(&format!("je {trap_neg}"));
                    self.line("movabsq $0x8000000000000000, %rdx");
                    self.line("cmpq %rdx, %rax");
                    self.line(&format!("je {trap_neg}"));
                    self.line(&format!("jmp {done}"));
                    self.line(&format!("{trap_nan}:"));
                    self.line("call flint_rt_float_trap_nan");
                    self.line(&format!("{trap_neg}:"));
                    self.line("call flint_rt_float_trap_neg");
                    self.line(&format!("{done}:"));
                    return Type::Float;
                }
                match op {
                    UnOp::Neg => {
                        // Constant folding: -N where N is an integer literal.
                        if let Expr::Int { value, .. } = **operand {
                            self.line(&format!("movq ${}, %rax", -value));
                            return Type::Int;
                        }
                        self.line("negq %rax");
                        // The minimum quiet integer has no negation inside the
                        // type, so the wrap that a bare negq performs is an
                        // overflow, and it reports like every other one.
                        let trap = self.label("negoverflow");
                        let done = self.label("negdone");
                        self.line(&format!("jo {trap}"));
                        self.line(&format!("jmp {done}"));
                        self.line(&format!("{trap}:"));
                        self.line("call flint_rt_overflow");
                        self.line(&format!("{done}:"));
                        Type::Int
                    }
                    UnOp::Not => {
                        self.line("xorq $1, %rax");
                        Type::Bool
                    }
                }
            }
            Expr::Binary { op, lhs, rhs, pos } => self.binary(*op, lhs, rhs, *pos, depth),
            Expr::Call {
                callee, args, pos, ..
            } => self.call(callee, args, *pos, depth),
            Expr::FieldAccess { object, name, pos } => {
                let ty = self.expr(object, None, depth);
                let Some(layout) = RecordLayout::of(ty.unaliased()) else {
                    self.error(
                        CodegenCode::UnknownRecordField,
                        *pos,
                        format!("field access requires a record, found {ty}"),
                    );
                    return Type::Never;
                };
                match layout.offset(name) {
                    Some(offset) => {
                        self.line(&format!("movq {offset}(%rax), %rax"));
                        layout.field_type(name).cloned().unwrap_or(Type::Never)
                    }
                    None => {
                        self.error(
                            CodegenCode::UnknownRecordField,
                            *pos,
                            format!("`{name}` is not a field of {ty}"),
                        );
                        Type::Never
                    }
                }
            }
            Expr::Array { elements, pos } => self.array(elements, *pos, want, depth),
            Expr::Index { object, index, pos } => self.index(object, index, *pos, depth),
            Expr::Record {
                fields,
                spread,
                pos,
            } => self.record(fields, spread.as_deref(), *pos, want, depth),
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => self.if_expr(cond, then_branch, else_branch.as_deref(), depth),
            Expr::Block { stmts, .. } => self.block(stmts, depth),
        }
    }

    /// Read a value out of a frame up the chain.
    fn load_local(&mut self, frames: usize, offset: isize) {
        if frames == 0 && !self.frame_chain {
            let address = format!("{}(%rsp)", self.frame as isize + offset);
            self.line(&format!("movq {address}, %rax"));
            return;
        }
        let address = format!("{offset}(%rbp)");
        if frames == 0 {
            self.line(&format!("movq {address}, %rax"));
            return;
        }
        self.line("movq (%rbp), %r11");
        for _ in 1..frames {
            self.line("movq (%r11), %r11");
        }
        self.line(&format!("movq {offset}(%r11), %rax"));
    }
    /// Two options, compared by their tag and then by their payload.
    ///
    /// A pointer comparison would call two equal options unequal, so the tag
    /// and the payload are read. The payload is compared by the rule its own
    /// kind carries, which is what makes a nested option or record compare
    /// correctly.
    fn option_equality(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        ty: &Type,
        depth: usize,
    ) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        let descriptor = self.option_descriptor(ty);
        self.line(&format!("movq {left}, %rdi"));
        self.line("movq %r13, %rsi");
        self.line(&format!("leaq {descriptor}(%rip), %rdx"));
        self.line("call flint_rt_option_eq");
        if matches!(op, BinOp::NotEq) {
            self.line("xorq $1, %rax");
        }
        Type::Bool
    }

    /// Two blocks, compared element by element.
    ///
    /// A block is a pair, so a pointer comparison would call two equal blocks
    /// unequal. The runtime reads the length first, refuses blocks of different
    /// lengths, and then compares every element by the rule its own kind
    /// carries, which is what makes a block of records or of strings compare
    /// correctly.
    fn array_equality(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        ty: &Type,
        depth: usize,
    ) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        let descriptor = self.array_descriptor(ty);
        self.line(&format!("movq {left}, %rdi"));
        self.line("movq %r13, %rsi");
        self.line(&format!("leaq {descriptor}(%rip), %rdx"));
        self.line("call flint_rt_array_eq");
        if matches!(op, BinOp::NotEq) {
            self.line("xorq $1, %rax");
        }
        Type::Bool
    }

    /// The descriptor a block comparison walks, emitted once per type.
    fn array_descriptor(&mut self, ty: &Type) -> String {
        let Type::Array(inner) = ty else {
            return String::new();
        };
        if let Some(name) = self
            .array_descriptors
            .iter()
            .find(|(existing, _)| existing == ty)
        {
            return name.1.clone();
        }
        let name = format!(".Larr_{}", self.array_descriptors.len());
        self.array_descriptors.push((ty.clone(), name.clone()));

        // Every element is one word at stride eight, so the descriptor names
        // the base offset and the kind of an element.
        let kind = match &**inner {
            Type::Str => 2,
            Type::Array(_) => 4,
            Type::Option(_) => 5,
            other if names_record(other) => 3,
            _ => 1,
        };
        // A payload that carries a descriptor of its own needs it here, so a
        // block of blocks compares all the way down.
        let nested = match &**inner {
            other if names_record(other) => self.record_descriptor(other, String::new()),
            Type::Array(_) => Some(self.array_descriptor(inner)),
            Type::Option(_) => Some(self.option_descriptor(inner)),
            _ => None,
        };
        match nested {
            Some(nested) => self.rodata.push_str(&format!(
                "{name}:\n    .quad 1\n    .quad 0, 8, {kind}, {nested}\n"
            )),
            None => self.rodata.push_str(&format!(
                "{name}:\n    .quad 1\n    .quad 0, 8, {kind}, 0\n"
            )),
        }
        name
    }

    /// The descriptor an option comparison walks, emitted once per type.
    fn option_descriptor(&mut self, ty: &Type) -> String {
        let Type::Option(inner) = ty else {
            return String::new();
        };
        if let Some(name) = self
            .option_descriptors
            .iter()
            .find(|(existing, _)| existing == ty)
        {
            return name.1.clone();
        }
        let name = format!(".Lopt_{}", self.option_descriptors.len());
        self.option_descriptors.push((ty.clone(), name.clone()));

        // The tag is the first word and the payload is the second, because an
        // option is a two-word block built by Some and None.
        let kind = match &**inner {
            Type::Str => 2,
            Type::Option(_) => 4,
            other if names_record(other) => 3,
            _ => 1,
        };
        // The nested descriptor only exists for a payload that carries one,
        // and both helpers return an option of their own.
        // Both nested helpers answer with an option, and a payload without a
        // nested descriptor carries none.
        let nested = match &**inner {
            other if names_record(other) => self.record_descriptor(other, String::new()),
            Type::Option(_) => Some(self.option_descriptor(inner)),
            _ => None,
        };
        match nested {
            Some(nested) => self.rodata.push_str(&format!(
                "{name}:\n    .quad 1\n    .quad 0, 8, {kind}, {nested}\n"
            )),
            None => self.rodata.push_str(&format!(
                "{name}:\n    .quad 1\n    .quad 0, 8, {kind}, 0\n"
            )),
        }
        name
    }

    /// Build one string from two, by the runtime.
    ///
    /// Both operands carry a pair of words, so four words meet the call and the
    /// answer is a fresh pair whose bytes are the left bytes and then the right
    /// ones.
    fn string_concat(&mut self, lhs: &Expr, rhs: &Expr, depth: usize) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        self.line(&format!("movq {left}, %r11"));
        self.line("movq (%r11), %rdi");
        self.line("movq 8(%r11), %rsi");
        self.line("movq %r13, %r11");
        self.line("movq (%r11), %rdx");
        self.line("movq 8(%r11), %rcx");
        // Inline flint_rt_str_concat(a, alen, b, blen) when all four spill
        // slots land at positive (%rsp) offsets; otherwise call the runtime.
        // The red zone below %rsp is not safe across callee calls, and
        // temp_slot(0) may hold a live value from a shallower depth.
        let all_positive = !self.frame_chain && self.frame > (depth + 4) * WORD;
        if all_positive {
            // Inline path. All spill slots at positive offsets.
            let right_base_slot = self.temp_slot(depth + 3);
            // 1. Save left_len, right_len, left_base, right_base
            self.line(&format!("movq %rsi, {}", self.temp_slot(depth)));       // left_len
            self.line(&format!("movq %rcx, {}", self.temp_slot(depth + 1)));   // right_len
            self.line(&format!("movq %rdi, {}", self.temp_slot(depth + 2)));   // left_base
            self.line(&format!("movq %rdx, {}", right_base_slot));             // right_base
            // 2. Compute total_len = left_len + right_len
            self.line("movq %rsi, %rax");          // rax = left_len
            self.line("addq %rcx, %rax");          // rax = total_len
            // 3. Allocate arena(total_len, 1)
            self.line("movq %rax, %rdi");          // rdi = total_len
            self.line("movq $1, %rsi");            // rsi = 1
            self.line("call flint_rt_alloc");      // %rax = block_ptr
            // 4. Copy left bytes: copy_bytes(block_ptr, left_base, left_len)
            //    Inlined: byte-by-byte copy loop.
            self.line("movq %rax, %rdi");          // %rdi = block_ptr (dst)
            self.line(&format!("movq {}, %rsi", self.temp_slot(depth + 2)));   // %rsi = left_base (src)
            self.line(&format!("movq {}, %rdx", self.temp_slot(depth)));       // %rdx = left_len (count)
            let copy_done_left = self.label("copy_done_left");
            self.line("xorq %rax, %rax");          // i = 0
            self.line(&format!("{copy_done_left}_loop:"));
            self.line("cmpq %rdx, %rax");
            self.line(&format!("je {copy_done_left}"));
            self.line("movzbq (%rsi,%rax,1), %r8");
            self.line("movb %r8b, (%rdi,%rax,1)");
            self.line("incq %rax");
            self.line(&format!("jmp {copy_done_left}_loop"));
            self.line(&format!("{copy_done_left}:"));
            self.line("movq %rdi, %rax");          // return dst = block_ptr
            // 5. Compute dest = block_ptr + left_len; save dest to reuse left_base slot
            self.line("movq %rax, %rcx");            // %rcx = block_ptr
            self.line(&format!("movq {}, %rax", self.temp_slot(depth)));       // %rax = left_len
            self.line("addq %rcx, %rax");            // %rax = dest
            self.line(&format!("movq %rax, {}", self.temp_slot(depth + 2)));   // reuse left_base slot
            // 6. Copy right bytes: copy_bytes(dest, right_base, right_len)
            //    Inlined: byte-by-byte copy loop.
            self.line("movq %rax, %rdi");            // %rdi = dest (dst)
            self.line(&format!("movq {}, %rsi", right_base_slot));             // %rsi = right_base (src)
            self.line(&format!("movq {}, %rdx", self.temp_slot(depth + 1)));   // %rdx = right_len (count)
            let copy_done_right = self.label("copy_done_right");
            self.line("xorq %rax, %rax");          // i = 0
            self.line(&format!("{copy_done_right}_loop:"));
            self.line("cmpq %rdx, %rax");
            self.line(&format!("je {copy_done_right}"));
            self.line("movzbq (%rsi,%rax,1), %r8");
            self.line("movb %r8b, (%rdi,%rax,1)");
            self.line("incq %rax");
            self.line(&format!("jmp {copy_done_right}_loop"));
            self.line(&format!("{copy_done_right}:"));
            self.line("movq %rdi, %rax");          // return dst = dest (not used, but correct)
            // 7. Allocate pair: flint_rt_alloc(16, 8)
            self.line("movq $16, %rdi");             // %rdi = 16
            self.line("movq $8, %rsi");              // %rsi = 8
            self.line("call flint_rt_alloc");        // %rax = pair_ptr
            // 8. pair[0] = block_ptr = dest - left_len
            self.line("movq %rax, %rdi");            // %rdi = pair_ptr
            self.line(&format!("movq {}, %rax", self.temp_slot(depth + 2)));   // %rax = dest
            self.line(&format!("subq {}, %rax", self.temp_slot(depth)));       // %rax = block_ptr
            self.line("movq %rax, (%rdi)");          // pair[0] = block_ptr
            // 9. pair[1] = total_len = left_len + right_len
            self.line(&format!("movq {}, %rax", self.temp_slot(depth)));       // %rax = left_len
            self.line(&format!("addq {}, %rax", self.temp_slot(depth + 1)));   // %rax = total_len
            self.line("movq %rax, 8(%rdi)");         // pair[1] = total_len
            // 10. Park pair_ptr in the left slot
            self.line("movq %rdi, %rax");            // %rax = pair_ptr
            self.line(&format!("movq %rax, {left}"));
            self.line(&format!("movq {left}, %rax"));
        } else {
            // Fallback: call the runtime flint_rt_str_concat directly.
            // Arguments are already in place: %rdi = left.base, %rsi = left.len,
            // %rdx = right.base, %rcx = right.len. The runtime returns a pair
            // pointer in %rax.
            self.line("call flint_rt_str_concat");
            self.line(&format!("movq %rax, {left}"));
            self.line(&format!("movq {left}, %rax"));
        }
        Type::Str
    }
    fn string_order(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, depth: usize) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        self.line(&format!("movq {left}, %r11"));
        self.line("movq (%r11), %rdi");
        self.line("movq 8(%r11), %rsi");
        self.line("movq %r13, %r11");
        self.line("movq (%r11), %rdx");
        self.line("movq 8(%r11), %rcx");
        // Inline flint_rt_str_cmp(a, alen, b, blen): byte-by-byte lexicographic
        // comparison. Returns 1 if left > right, -1 if left < right, 0 if equal.
        let diff = self.label("str_cmp_diff");
        let left_gt = self.label("str_cmp_left_gt");
        let left_lt = self.label("str_cmp_left_lt");
        let done_eq = self.label("str_cmp_done_eq");
        let len_eq = self.label("str_cmp_len_eq");
        let left_longer = self.label("str_cmp_left_longer");
        let right_longer = self.label("str_cmp_right_longer");
        let done = self.label("str_cmp_done");
        let shared_alen = self.label("str_cmp_shared_alen");
        let cmp_loop = self.label("str_cmp_loop");
        // shared = min(alen, blen) in %r8
        self.line("movq %rsi, %r8");          // r8 = alen
        self.line("cmpq %rcx, %r8");          // compare alen with blen
        self.line(&format!("jle {shared_alen}"));  // if alen <= blen, shared = alen
        self.line("movq %rcx, %r8");          // shared = blen
        self.line(&format!("{shared_alen}:"));
        // loop counter in %r9
        self.line("xorq %r9, %r9");           // i = 0
        self.line(&format!("{cmp_loop}:"));
        self.line("cmpq %r8, %r9");           // i vs shared
        self.line(&format!("je {done_eq}"));  // all shared bytes equal
        self.line("movzbq (%rdi,%r9,1), %r10");   // left byte
        self.line("movzbq (%rdx,%r9,1), %r11");   // right byte
        self.line("cmpq %r11, %r10");
        self.line(&format!("jne {diff}"));
        self.line("incq %r9");
        self.line(&format!("jmp {cmp_loop}"));
        self.line(&format!("{diff}:"));       // found a differing byte
        self.line("cmpq %r11, %r10");
        self.line(&format!("jg {left_gt}"));  // left > right -> return 1
        self.line(&format!("jmp {left_lt}")); // left < right -> return -1
        self.line(&format!("{left_gt}:"));
        self.line("movq $1, %rax");
        self.line(&format!("jmp {done}"));
        self.line(&format!("{left_lt}:"));
        self.line("movq $-1, %rax");
        self.line(&format!("jmp {done}"));
        self.line(&format!("{done_eq}:"));
        self.line("cmpq %rcx, %rsi");         // alen vs blen
        self.line(&format!("je {len_eq}"));
        self.line(&format!("jmp {left_longer}"));
        self.line(&format!("jmp {right_longer}"));
        self.line(&format!("{len_eq}:"));
        self.line("xorq %rax, %rax");         // return 0
        self.line(&format!("jmp {done}"));
        self.line(&format!("{left_longer}:"));
        self.line("movq $1, %rax");
        self.line(&format!("jmp {done}"));
        self.line(&format!("{right_longer}:"));
        self.line("movq $-1, %rax");
        self.line(&format!("jmp {done}"));
        self.line(&format!("{done}:"));
        // The inline comparison answers one, zero, or minus one, so the
        // operator is a pair of comparisons against that answer.
        let is_true = self.label("str_cmp_true");
        let is_false = self.label("str_cmp_false");
        let after = self.label("str_cmp_after");
        match op {
            BinOp::Lt => {
                self.line("cmpq $-1, %rax");
                self.line(&format!("je {is_true}"));
                self.line(&format!("jmp {is_false}"));
            }
            BinOp::Gt => {
                self.line("cmpq $1, %rax");
                self.line(&format!("je {is_true}"));
                self.line(&format!("jmp {is_false}"));
            }
            BinOp::LtEq => {
                self.line("cmpq $1, %rax");
                self.line(&format!("je {is_false}"));
                self.line(&format!("jmp {is_true}"));
            }
            _ => {
                self.line("cmpq $-1, %rax");
                self.line(&format!("je {is_false}"));
                self.line(&format!("jmp {is_true}"));
            }
        }
        self.line(&format!("{is_true}:"));
        self.line("movq $1, %rax");
        self.line(&format!("jmp {after}"));
        self.line(&format!("{is_false}:"));
        self.line("xorq %rax, %rax");
        self.line(&format!("{after}:"));
        Type::Bool
    }

    /// Two floats, with the operator the runtime answers.
    /// a float holds: finite, one sign for zero, and never unordered.
    fn float_binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, depth: usize) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");
        self.line(&format!("movq {left}, %rdi"));
        self.line("movq %r13, %rsi");
        // Inline float operations using SSE instructions, with the same
        // trap semantics the runtime provides: NaN comparisons trap, division
        // by zero traps, non-finite results trap, and negative zero traps.
        let left_slot = self.temp_slot(depth).to_string();
        self.line(&format!("movq {}, %xmm0", left_slot));
        self.line("movq %r13, %xmm1");
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                let trap = self.label("float_trap");
                let done = self.label("float_done");
                let trap_fn = match op {
                    BinOp::Add => "flint_rt_float_trap_sum",
                    BinOp::Sub => "flint_rt_float_trap_diff",
                    BinOp::Mul => "flint_rt_float_trap_prod",
                    BinOp::Div => "flint_rt_float_trap_quot",
                    _ => unreachable!(),
                };
                // Division: check divisor for +0.0 or -0.0 before dividing.
                if matches!(op, BinOp::Div) {
                    let div_zero = self.label("float_div_zero");
                    self.line("movq %xmm1, %rax");
                    self.line("movabsq $0x7fffffffffffffff, %rcx");
                    self.line("andq %rcx, %rax");
                    self.line("testq %rax, %rax");
                    self.line(&format!("jz {div_zero}"));
                    match op {
                        BinOp::Div => self.line("divsd %xmm1, %xmm0"),
                        _ => unreachable!(),
                    }
                    // Check result: exponent all 1s means infinity or NaN; also
                    // reject negative zero (the language holds one sign for zero).
                    self.line("movq %xmm0, %rax");
                    self.line("movq %rax, %rcx");
                    self.line("shrq $52, %rcx");
                    self.line("andq $0x7ff, %rcx");
                    self.line("cmpq $0x7ff, %rcx");
                    self.line(&format!("je {trap}"));
                    self.line("movabsq $0x8000000000000000, %rdx");
                    self.line("cmpq %rdx, %rax");
                    self.line(&format!("je {trap}"));
                    self.line(&format!("jmp {done}"));
                    self.line(&format!("{div_zero}:"));
                    self.line("call flint_rt_float_trap_div_zero");
                    self.line(&format!("{trap}:"));
                    self.line(&format!("call {trap_fn}"));
                    self.line(&format!("{done}:"));
                    Type::Float
                } else {
                    match op {
                        BinOp::Add => self.line("addsd %xmm1, %xmm0"),
                        BinOp::Sub => self.line("subsd %xmm1, %xmm0"),
                        BinOp::Mul => self.line("mulsd %xmm1, %xmm0"),
                        _ => unreachable!(),
                    }
                    // Check result: exponent all 1s means infinity or NaN; also
                    // reject negative zero (the language holds one sign for zero).
                    self.line("movq %xmm0, %rax");
                    self.line("movq %rax, %rcx");
                    self.line("shrq $52, %rcx");
                    self.line("andq $0x7ff, %rcx");
                    self.line("cmpq $0x7ff, %rcx");
                    self.line(&format!("je {trap}"));
                    self.line("movabsq $0x8000000000000000, %rdx");
                    self.line("cmpq %rdx, %rax");
                    self.line(&format!("je {trap}"));
                    self.line(&format!("jmp {done}"));
                    self.line(&format!("{trap}:"));
                    self.line(&format!("call {trap_fn}"));
                    self.line(&format!("{done}:"));
                    Type::Float
                }
            }
            BinOp::Lt => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("setb %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            BinOp::LtEq => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("setbe %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            BinOp::Gt => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("seta %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            BinOp::GtEq => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("setae %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            BinOp::Eq => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("sete %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            BinOp::NotEq => {
                let trap = self.label("float_nan");
                let done = self.label("float_cmp_done");
                self.line("ucomisd %xmm1, %xmm0");
                self.line(&format!("jp {trap}"));
                self.line("setne %al");
                self.line("movzbq %al, %rax");
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_float_trap_nan");
                self.line(&format!("{done}:"));
                Type::Bool
            }
            _ => unreachable!(),
        }
    }

    /// Element-wise float array operations: [float] op [float] -> [float].
    /// Uses SSE packed instructions (addpd, subpd, mulpd, divpd) processing
    /// two elements per instruction, with a scalar tail for odd lengths.
    fn float_array_binary(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        _pos: Pos,
        depth: usize,
    ) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        // A Flint array value is a pointer to a header block:
        //   header+0 = data pointer (address of the float elements)
        //   header+8 = length (element count)
        // Load both header pointers into callee-saved registers so they
        // survive the flint_rt_alloc calls.
        self.line(&format!("movq {left}, %rdi"));   // %rdi = left header pointer (from slot)
        self.line("movq %rdi, %r12");               // %r12 = left header pointer (callee-saved, copy without dereference)

        // Right header pointer is already in %r13 (callee-saved, set above).

        // Load left length for the allocation size (header+8), while %rdi
        // still holds the header pointer.
        self.line("movq 8(%rdi), %rsi");            // %rsi = left length (header+8)

        // Now load left data_ptr (header+0) into %rdi, overwriting the header pointer.
        self.line("movq (%rdi), %rdi");             // %rdi = left data_ptr (header+0)
        self.line("movq (%r13), %rdx");             // %rdx = right data_ptr (header+0)
        self.line("movq 8(%r13), %r8");             // %r8 = right length (header+8)

        // ---- Allocate result data block: length * 8 bytes ----
        self.line("movq %rsi, %rax");               // %rax = left length
        self.line("shlq $3, %rax");                 // %rax = length * 8 (byte size)
        self.line("movq %rax, %rdi");               // %rdi = size in bytes
        self.line("movq $8, %rsi");                 // %rsi = align = 8
        self.line("call flint_rt_alloc");           // clobbers caller-saved regs
        self.line("movq %rax, %rbx");               // %rbx = result data_ptr (callee-saved)

        // ---- Allocate result header block: 16 bytes ----
        self.line("movq $16, %rdi");                // %rdi = 16 bytes
        self.line("movq $8, %rsi");                 // %rsi = align = 8
        self.line("call flint_rt_alloc");           // clobbers caller-saved regs again
        self.line("movq %rax, %r14");               // %r14 = result header pointer (callee-saved)

        // ---- Reload left and right after calls (callee-saved regs survived) ----
        self.line("movq (%r12), %rdi");             // %rdi = left data_ptr (header+0)
        self.line("movq 8(%r12), %r9");             // %r9 = left length (header+8)
        self.line("movq (%r13), %rdx");             // %rdx = right data_ptr (header+0)
        self.line("movq 8(%r13), %r8");             // %r8 = right length (header+8)

        // ---- Set up result header: [data_ptr, length] ----
        self.line("movq %rbx, (%r14)");             // header+0 = result data_ptr
        self.line("movq %r9, 8(%r14)");             // header+8 = left length

        // Loop through elements two at a time with SSE packed instructions.
        // %rax = loop counter i, %rcx = len - 1 (last valid pair start index).
        let loop_start = self.label("float_array_loop");
        let loop_done = self.label("float_array_done");
        let skip_odd = self.label("float_array_skip_odd");

        self.line("xorq %rax, %rax");          // i = 0
        self.line("movq %r9, %rcx");           // rcx = len
        self.line("subq $1, %rcx");            // rcx = len - 1

        self.line(&format!("{loop_start}:"));
        self.line("cmpq %rax, %rcx");          // i vs len-1
        self.line(&format!("jle {loop_done}")); // if i >= len-1, done (no more pairs)

        // Load 2 floats from left at index i
        self.line("movupd (%rdi,%rax,8), %xmm0");
        // Load 2 floats from right at index i
        self.line("movupd (%rdx,%rax,8), %xmm1");

        match op {
            BinOp::Add => self.line("addpd %xmm1, %xmm0"),
            BinOp::Sub => self.line("subpd %xmm1, %xmm0"),
            BinOp::Mul => self.line("mulpd %xmm1, %xmm0"),
            BinOp::Div => self.line("divpd %xmm1, %xmm0"),
            _ => unreachable!(),
        }

        // Store 2 floats to result at index i
        self.line("movupd %xmm0, (%rbx,%rax,8)");

        // i += 2
        self.line("addq $2, %rax");
        self.line(&format!("jmp {loop_start}"));

        self.line(&format!("{loop_done}:"));

        // Handle odd element at index len-1 (if len is odd).
        self.line("movq %r9, %rax");           // rax = len
        self.line("andq $1, %rax");            // rax = len & 1 (1 if odd)
        self.line(&format!("je {skip_odd}"));  // if even, skip

        // Process element at index len-1.
        self.line("movq %r9, %rcx");           // rcx = len
        self.line("subq $1, %rcx");            // rcx = len - 1 (last index)
        self.line("movsd (%rdi,%rcx,8), %xmm0");   // load left element
        self.line("movsd (%rdx,%rcx,8), %xmm1");   // load right element
        match op {
            BinOp::Add => self.line("addsd %xmm1, %xmm0"),
            BinOp::Sub => self.line("subsd %xmm1, %xmm0"),
            BinOp::Mul => self.line("mulsd %xmm1, %xmm0"),
            BinOp::Div => self.line("divsd %xmm1, %xmm0"),
            _ => unreachable!(),
        }
        self.line("movsd %xmm0, (%rbx,%rcx,8)");   // store result

        self.line(&format!("{skip_odd}:"));

        // Return result header pointer (%r14 survived the loop).
        self.line("movq %r14, %rax");
        Type::Array(Box::new(Type::Float))
    }

    /// Element-wise float array comparisons: [float] op [float] -> [bool].
    /// Uses SSE scalar comparisons (ucomisd + setcc) for each element,
    /// storing 0 or 1 as i64 bool values in the result block.
    fn float_array_compare(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        _pos: Pos,
        depth: usize,
    ) -> Type {
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");

        // A Flint array value is a pointer to a header block:
        //   header+0 = data pointer (address of the float elements)
        //   header+8 = length (element count)
        // Load both header pointers into callee-saved registers so they
        // survive the flint_rt_alloc calls.
        self.line(&format!("movq {left}, %rdi"));   // %rdi = left header pointer (from slot)
        self.line("movq %rdi, %r12");               // %r12 = left header pointer (callee-saved)

        // Right header pointer is already in %r13 (callee-saved, set above).

        // Load left length for the allocation size (header+8), while %rdi
        // still holds the header pointer.
        self.line("movq 8(%rdi), %rsi");            // %rsi = left length (header+8)

        // Now load left data_ptr (header+0) into %rdi.
        self.line("movq (%rdi), %rdi");             // %rdi = left data_ptr (header+0)
        self.line("movq (%r13), %rdx");             // %rdx = right data_ptr (header+0)
        self.line("movq 8(%r13), %r8");             // %r8 = right length (header+8)

        // ---- Allocate result data block: length * 8 bytes ----
        self.line("movq %rsi, %rax");               // %rax = left length
        self.line("shlq $3, %rax");                 // %rax = length * 8 (byte size)
        self.line("movq %rax, %rdi");               // %rdi = size in bytes
        self.line("movq $8, %rsi");                 // %rsi = align = 8
        self.line("call flint_rt_alloc");           // clobbers caller-saved regs
        self.line("movq %rax, %rbx");               // %rbx = result data_ptr (callee-saved)

        // ---- Allocate result header block: 16 bytes ----
        self.line("movq $16, %rdi");                // %rdi = 16 bytes
        self.line("movq $8, %rsi");                 // %rsi = align = 8
        self.line("call flint_rt_alloc");           // clobbers caller-saved regs again
        self.line("movq %rax, %r14");               // %r14 = result header pointer (callee-saved)

        // ---- Reload left and right after calls (callee-saved regs survived) ----
        self.line("movq (%r12), %rdi");             // %rdi = left data_ptr (header+0)
        self.line("movq 8(%r12), %r9");             // %r9 = left length (header+8)
        self.line("movq (%r13), %rdx");             // %rdx = right data_ptr (header+0)
        self.line("movq 8(%r13), %r8");             // %r8 = right length (header+8)

        // ---- Set up result header: [data_ptr, length] ----
        self.line("movq %rbx, (%r14)");             // header+0 = result data_ptr
        self.line("movq %r9, 8(%r14)");             // header+8 = left length

        // SSE comparison immediate for ucomisd-based setcc.
        // Map each BinOp to its setcc condition code.
        let setcc = match op {
            BinOp::Eq => "sete",
            BinOp::NotEq => "setne",
            BinOp::Lt => "setb",
            BinOp::LtEq => "setbe",
            BinOp::Gt => "seta",
            BinOp::GtEq => "setae",
            _ => unreachable!(),
        };

        // Loop through elements one at a time with scalar SSE comparisons.
        // %rax = loop counter i, %rcx = len - 1 (last valid index).
        let loop_start = self.label("float_array_cmp_loop");
        let loop_done = self.label("float_array_cmp_done");

        self.line("xorq %rax, %rax");          // i = 0
        self.line("movq %r9, %rcx");           // rcx = len
        self.line("subq $1, %rcx");            // rcx = len - 1

        self.line(&format!("{loop_start}:"));
        self.line("cmpq %rax, %rcx");          // i vs len-1
        self.line(&format!("jl {loop_done}")); // if i > len-1, done

        // Load left element at index i
        self.line("movsd (%rdi,%rax,8), %xmm0");
        // Load right element at index i
        self.line("movsd (%rdx,%rax,8), %xmm1");
        // Compare: ucomisd %xmm1, %xmm0 sets flags from left vs right
        self.line("ucomisd %xmm1, %xmm0");
        // Extract comparison result as 0 or 1 in %r10 (preserve %rax = i)
        self.line(&format!("{} %r10b", setcc));
        self.line("movzbq %r10b, %r10");         // %r10 = bool result (0 or 1)
        // Store bool result at index i
        self.line("movq %r10, (%rbx,%rax,8)");

        // i += 1
        self.line("incq %rax");
        self.line(&format!("jmp {loop_start}"));

        self.line(&format!("{loop_done}:"));

        // Return result header pointer (%r14 survived the loop).
        self.line("movq %r14, %rax");
        Type::Array(Box::new(Type::Bool))
    }

    /// Two strings, compared byte for byte through the runtime.
    ///
    /// A Flint string is a pointer to its bytes, so comparing the pointers
    /// would call two equal strings unequal. The bytes are compared instead.
    fn string_equality(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        _pos: Pos,
        depth: usize,
    ) -> Type {
        // The right side waits in one frame word while the left side evaluates,
        // and the left side then waits in a register. Two frame words would
        // reach into the locals the parameters occupy.
        // The left operand runs first, because the order a program writes is
        // the order it observes, and a bridge call prints while it runs. The
        // word the left value waits in is the one below the words the right
        // side uses, so the right side cannot reach it.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, None, depth + 1);
        self.line("movq %rax, %r13");
        self.line(&format!("movq {left}, %r11"));
        self.line("movq (%r11), %rdi");
        self.line("movq 8(%r11), %rsi");
        self.line("movq %r13, %r11");
        self.line("movq (%r11), %rdx");
        self.line("movq 8(%r11), %rcx");
        // Inline flint_rt_str_eq(a, alen, b, blen): byte-by-byte comparison.
        // Both operand pairs are already in registers: %rdi/%rsi = left base/len,
        // %rdx/%rcx = right base/len. Returns 1 for equal, 0 for not equal.
        let neq = self.label("str_neq");
        let eq = self.label("str_eq");
        let done = self.label("str_eq_done");
        // Compare lengths first.
        self.line("cmpq %rcx, %rsi");
        self.line(&format!("jne {neq}"));
        // Loop counter in %rax.
        self.line("xorq %rax, %rax");          // i = 0
        self.line(&format!("{neq}_loop:"));
        self.line("cmpq %rsi, %rax");
        self.line(&format!("je {eq}"));        // i == len, all equal
        // Load left byte into %r8, right byte into %r9.
        self.line("movzbq (%rdi,%rax,1), %r8");
        self.line("movzbq (%rdx,%rax,1), %r9");
        self.line("cmpq %r9, %r8");
        self.line(&format!("jne {neq}"));
        self.line("incq %rax");
        self.line(&format!("jmp {neq}_loop"));
        self.line(&format!("{neq}:"));
        self.line("xorq %rax, %rax");          // result = 0 (not equal)
        self.line(&format!("jmp {done}"));
        self.line(&format!("{eq}:"));
        self.line("movq $1, %rax");            // result = 1 (equal)
        self.line(&format!("{done}:"));
        if matches!(op, BinOp::NotEq) {
            self.line("xorq $1, %rax");
        }
        Type::Bool
    }

    /// Two records, compared field by field through the descriptor the runtime
    /// walks, because a Flint record is a pointer and comparing the pointers
    /// would call two equal records unequal.
    fn record_equality(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        ty: &Type,
        depth: usize,
    ) -> Type {
        // One frame word and one register, so the comparison never reaches into
        // the locals the parameters occupy.
        //
        // The right side answers to the left's type, because the descriptor
        // that walks the comparison is the left's, and it applies each offset
        // to both blocks. A literal evaluated with no expected type would lay
        // its fields out in the order it was written and land under the wrong
        // offsets, which made two equal records compare unequal.
        let left = self.temp_slot(depth);
        let _ = self.expr(lhs, None, depth);
        self.line(&format!("movq %rax, {left}"));
        let _ = self.expr(rhs, Some(ty), depth + 1);
        self.line("movq %rax, %r13");

        let descriptor = self
            .record_descriptor(ty, String::new())
            .unwrap_or_default();
        self.line(&format!("movq {left}, %rdi"));
        self.line("movq %r13, %rsi");
        self.line(&format!("leaq {descriptor}(%rip), %rdx"));
        self.line("call flint_rt_record_eq");
        if matches!(op, BinOp::NotEq) {
            self.line("xorq $1, %rax");
        }
        Type::Bool
    }

    /// The descriptor a record comparison walks, emitted once per type.
    ///
    /// Each entry names the offset a field sits at, its kind, and for a nested
    /// record the descriptor that describes the nested type, so a record of any
    /// depth compares without the emitter walking it inline.
    fn record_descriptor(&mut self, ty: &Type, path: String) -> Option<String> {
        let layout = RecordLayout::of(ty.unaliased())?;
        if let Some((_, name)) = self
            .record_descriptors
            .iter()
            .find(|(existing, _)| *existing == *ty)
        {
            return Some(name.clone());
        }
        let name = format!(".Lrec_{}", self.record_descriptors.len());
        self.record_descriptors.push((ty.clone(), name.clone()));

        let slots = layout.fields.clone();
        let mut body = format!("    .quad {}\n", slots.len());
        for slot in &slots {
            // The kind says what the field holds, and the runtime reads the
            // value by the rule that kind carries. A field holding an option or
            // a block is not a word, and comparing its address would call two
            // equal values unequal.
            let kind = match &slot.ty {
                Type::Str => 2,
                Type::Option(_) => 4,
                Type::Array(_) => 5,
                other if names_record(other) => 3,
                _ => 1,
            };
            let nested = match &slot.ty {
                other if names_record(other) => {
                    self.record_descriptor(other, format!("{path}->{}", slot.name))
                }
                Type::Option(_) => Some(self.option_descriptor(&slot.ty)),
                Type::Array(_) => Some(self.array_descriptor(&slot.ty)),
                _ => None,
            };
            // Every entry is three words, stride fixed, so the runtime walks
            // them without reading the kind first.
            match nested {
                Some(nested) => {
                    body.push_str(&format!("    .quad {}, {kind}, {nested}\n", slot.offset))
                }
                None => body.push_str(&format!("    .quad {}, {kind}, 0\n", slot.offset)),
            }
        }
        self.rodata.push_str(&format!("{name}:\n{body}"));
        Some(name)
    }

    fn binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, pos: Pos, depth: usize) -> Type {
        // Constant folding: if both operands are integer literals, compute at
        // compile time. This avoids emitting runtime arithmetic for constant
        // expressions like 1000000 % 997. Add/Sub/Mul are not folded because
        // they can overflow at runtime, and the language traps on overflow.
        if let (Expr::Int { value: left, .. }, Expr::Int { value: right, .. }) = (lhs, rhs) {
            let left = *left;
            let right = *right;
            let result = match op {
                BinOp::Div => {
                    if right == 0 {
                        None // division by zero: let runtime trap
                    } else {
                        Some(left.wrapping_div(right))
                    }
                }
                BinOp::Rem => {
                    if right == 0 {
                        None // remainder by zero: let runtime trap
                    } else {
                        Some(left.wrapping_rem(right))
                    }
                }
                BinOp::Eq => Some((left == right) as i64),
                BinOp::NotEq => Some((left != right) as i64),
                BinOp::Lt => Some((left < right) as i64),
                BinOp::LtEq => Some((left <= right) as i64),
                BinOp::Gt => Some((left > right) as i64),
                BinOp::GtEq => Some((left >= right) as i64),
                _ => None, // not foldable (Add/Sub/Mul can overflow)
            };
            if let Some(result) = result {
                self.line(&format!("movq ${result}, %rax"));
                return Type::Int;
            }
        }

        if matches!(op, BinOp::Eq | BinOp::NotEq) {
            let left = self.infer(lhs);
            let right = self.infer(rhs);
            if matches!(left, Type::Str) && matches!(right, Type::Str) {
                return self.string_equality(op, lhs, rhs, pos, depth);
            }
            if matches!(left, Type::Record(_)) && matches!(right, Type::Record(_)) {
                return self.record_equality(op, lhs, rhs, &left, depth);
            }
            if matches!(left, Type::Option(_)) && matches!(right, Type::Option(_)) {
                return self.option_equality(op, lhs, rhs, &left, depth);
            }
            // Element-wise float array comparison: [float] == [float] -> [bool].
            if matches!(left, Type::Array(ref inner) if **inner == Type::Float)
                && matches!(right, Type::Array(ref inner) if **inner == Type::Float)
            {
                return self.float_array_compare(op, lhs, rhs, pos, depth);
            }
            if matches!(left, Type::Array(_)) && matches!(right, Type::Array(_)) {
                return self.array_equality(op, lhs, rhs, &left, depth);
            }
            if is_aggregate(&left) || is_aggregate(&right) {
                self.error(
                    CodegenCode::EqualityOnAggregate,
                    pos,
                    format!(
                        "`{}` compares two aggregates, and comparing two immutable copies by address would be a lie",
                        op.symbol()
                    ),
                );
                return Type::Never;
            }
        }
        // A float's arithmetic and comparison call into the runtime as well,
        // because the runtime is where a value that does not exist traps. A
        // float is its bits in a word, so the two words meet a call and the
        // answer is one word back.
        if matches!(
            op,
            BinOp::Add
                | BinOp::Sub
                | BinOp::Mul
                | BinOp::Div
                | BinOp::Lt
                | BinOp::LtEq
                | BinOp::Gt
                | BinOp::GtEq
                | BinOp::Eq
                | BinOp::NotEq
        ) {
            let left = self.infer(lhs);
            let right = self.infer(rhs);
            if left == Type::Float && right == Type::Float {
                return self.float_binary(op, lhs, rhs, depth);
            }
        }

        // Element-wise float array operations: [float] op [float] -> [float],
        // inlined with SSE packed instructions instead of a runtime call.
        if matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
            let left = self.infer(lhs);
            let right = self.infer(rhs);
            if matches!(left, Type::Array(inner) if *inner == Type::Float)
                && matches!(right, Type::Array(inner) if *inner == Type::Float)
            {
                return self.float_array_binary(op, lhs, rhs, pos, depth);
            }
        }

        // Element-wise float array comparisons: [float] op [float] -> [bool],
        // inlined with SSE scalar comparisons instead of a runtime call.
        if matches!(
            op,
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq
        ) {
            let left = self.infer(lhs);
            let right = self.infer(rhs);
            if matches!(left, Type::Array(ref inner) if **inner == Type::Float)
                && matches!(right, Type::Array(ref inner) if **inner == Type::Float)
            {
                return self.float_array_compare(op, lhs, rhs, pos, depth);
            }
        }

        // Adding two strings, and ordering them, both call into the runtime,
        // because a string is a pointer to its bytes and neither operation can
        // be done with one instruction.
        if matches!(
            op,
            BinOp::Add | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq
        ) {
            let left = self.infer(lhs);
            let right = self.infer(rhs);
            if left == Type::Str && right == Type::Str {
                if matches!(op, BinOp::Add) {
                    return self.string_concat(lhs, rhs, depth);
                }
                return self.string_order(op, lhs, rhs, depth);
            }
        }

        // The left operand runs first, for the reason the string and float
        // paths give: the written order is the observable one. Two leaves
        // cannot trap, so the fast path builds the right one first: it parks in
        // %rcx with one move and the left one lands in %rax, which is the pair
        // the operations below already expect.
        //
        // A left operand that is not a leaf waits in a register instead of a
        // word of the frame, because a word of the frame is read twice: once
        // when the left operand is stored into it and once when the operation
        // wants it back. A register is read by the operation itself, and the
        // register is a callee-saved one so a right operand that calls out
        // leaves it alone. The one operation that may not take the register is
        // the one inside a right operand that is itself parked: the register is
        // already holding the outer left operand, so `parks` counts how deep
        // that nesting runs.
        let parked = if simple_operand(lhs) && simple_operand(rhs) {
            self.expr(rhs, None, depth + 1);
            self.line("movq %rax, %rcx");
            self.expr(lhs, None, depth);
            false
        } else if self.parks == 0 && self.parks_approved {
            let _ = self.expr(lhs, None, depth);
            self.line("movq %rax, %r15");
            self.parks += 1;
            let _ = self.expr(rhs, None, depth + 1);
            self.parks -= 1;
            self.parks_used = true;
            self.static_parks += 1;
            true
        } else {
            let _ = self.expr(lhs, None, depth);
            self.line(&format!("movq %rax, {}", self.temp_slot(depth)));
            let _ = self.expr(rhs, None, depth + 1);
            self.line(&format!("movq %rax, {}", self.temp_slot(depth + 1)));
            self.line(&format!("movq {}, %rax", self.temp_slot(depth)));
            self.line(&format!("movq {}, %rcx", self.temp_slot(depth + 1)));
            false
        };
        // Where the two operands meet: a parked left is in the register it
        // waited in with the right operand's answer in `%rax`, and an unparked
        // left is in `%rax` with the right operand in `%rcx`.
        let (left, right) = if parked { ("%r15", "%rax") } else { ("%rax", "%rcx") };
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let instruction = match op {
                    BinOp::Add => format!("addq {right}, {left}"),
                    BinOp::Sub => format!("subq {right}, {left}"),
                    _ => format!("imulq {right}, {left}"),
                };
                self.line(&instruction);
                // A parked left is the register the operation wrote, and every
                // reader of the answer expects the word in `%rax`. The move does
                // not touch the overflow flag the next line reads.
                if parked {
                    self.line("movq %r15, %rax");
                }
                let trap = self.label("overflow");
                let done = self.label("overflowdone");
                self.line(&format!("jo {trap}"));
                self.line(&format!("jmp {done}"));
                self.line(&format!("{trap}:"));
                self.line("call flint_rt_overflow");
                self.line(&format!("{done}:"));
                Type::Int
            }
            BinOp::Div | BinOp::Rem => {
                // Strength reduction for remainder by a power of two:
                // x % 2^n == x & (2^n - 1) for non-negative x; for signed
                // correctness with negative x, we fix the sign after masking.
                // `idiv` reads its dividend from `%rax` and its divisor from
                // `%rcx`, so a parked pair is moved into the two words the
                // division expects rather than read from the frame.
                if op == BinOp::Rem {
                    if let Expr::Int { value, .. } = rhs {
                        if *value > 0 && (*value & (*value - 1)) == 0 {
                            // value is a power of 2: mask instead of divide.
                            let mask = value - 1;
                            if parked {
                                self.line("movq %rax, %rcx");
                                self.line("movq %r15, %rax");
                            }
                            self.line("movq %rax, %r11");              // save x
                            self.line(&format!("andq ${mask}, %rax")); // rax = x & mask
                            self.line("testq %rax, %rax");             // zero result: sign irrelevant
                            let neg = self.label("remneg");
                            let done = self.label("remdone");
                            self.line(&format!("jz {done}"));
                            self.line("testq %r11, %r11");             // check sign of x
                            self.line(&format!("js {neg}"));
                            self.line(&format!("jmp {done}"));
                            self.line(&format!("{neg}:"));
                            self.line("negq %rax");                    // fix sign for negative x
                            self.line(&format!("{done}:"));
                            Type::Int
                        } else {
                            if parked {
                                self.line("movq %rax, %rcx");
                                self.line("movq %r15, %rax");
                            }
                            self.division(true);
                            Type::Int
                        }
                    } else {
                        if parked {
                            self.line("movq %rax, %rcx");
                            self.line("movq %r15, %rax");
                        }
                        self.division(true);
                        Type::Int
                    }
                } else {
                    if parked {
                        self.line("movq %rax, %rcx");
                        self.line("movq %r15, %rax");
                    }
                    self.division(false);
                    Type::Int
                }
            }
            BinOp::Eq | BinOp::NotEq | BinOp::Lt | BinOp::LtEq | BinOp::Gt | BinOp::GtEq => {
                // `cmpq src, dst` reads `dst - src`, so the left operand names
                // the word it waited in whichever one that is.
                self.line(&format!("cmpq {right}, {left}"));
                let set = match op {
                    BinOp::Eq => "sete %al",
                    BinOp::NotEq => "setne %al",
                    BinOp::Lt => "setl %al",
                    BinOp::LtEq => "setle %al",
                    BinOp::Gt => "setg %al",
                    _ => "setge %al",
                };
                self.line(set);
                self.line("movzbq %al, %rax");
                Type::Bool
            }
        }
    }

    /// Division and remainder, with a divisor test before `idiv`.
    fn division(&mut self, remainder: bool) {
        let zero = self.label("divzero");
        let go = self.label("divgo");
        let slow = self.label("divoverflow");
        let done = self.label("divdone");
        self.line("testq %rcx, %rcx");
        self.line(&format!("jz {zero}"));
        // `idiv` faults on the signed minimum divided by minus one, which is an
        // overflow rather than a division problem, so it takes the overflow trap.
        self.line("cmpq $-1, %rcx");
        self.line(&format!("jne {go}"));
        self.line(&format!("movabsq ${INT64_MIN}, %rdx"));
        self.line("cmpq %rdx, %rax");
        self.line(&format!("je {slow}"));
        self.line(&format!("{go}:"));
        self.line("cqo");
        self.line("idivq %rcx");
        if remainder {
            self.line("movq %rdx, %rax");
        }
        self.line(&format!("jmp {done}"));
        self.line(&format!("{zero}:"));
        self.line("call flint_rt_div_zero");
        self.line(&format!("{slow}:"));
        self.line("call flint_rt_overflow");
        self.line(&format!("{done}:"));
    }

    fn if_expr(
        &mut self,
        cond: &Expr,
        then_branch: &Expr,
        else_branch: Option<&Expr>,
        depth: usize,
    ) -> Type {
        let _ = self.expr(cond, None, depth);
        // Three labels per site: the arm to take, the other arm, and the join.
        let then = self.label("ifthen");
        let other = self.label("ifelse");
        let end = self.label("ifend");
        self.line("testq %rax, %rax");
        self.line(&format!("jz {other}"));
        self.line(&format!("jmp {then}"));
        self.line(&format!("{then}:"));
        let then_ty = self.expr(then_branch, None, depth);
        self.line(&format!("jmp {end}"));
        self.line(&format!("{other}:"));
        let else_ty = match else_branch {
            Some(branch) => self.expr(branch, None, depth),
            None => {
                self.line("xorl %eax, %eax");
                Type::Unit
            }
        };
        self.line(&format!("{end}:"));
        match else_branch {
            Some(_) if then_ty == Type::Never => else_ty,
            Some(_) if else_ty == Type::Never => then_ty,
            Some(_) if then_ty == else_ty => then_ty,
            Some(_) => Type::Never,
            None => Type::Unit,
        }
    }

    /// A record literal: allocate, then store every field at its offset.
    /// Build one block of values from its elements.
    ///
    /// A block is a pair in the arena: the first word names the values, laid out
    /// one per word, and the second names how many there are. The pair is what a
    /// value of type `[T]` holds, and the length travels with it so a reader can
    /// check a bound.
    fn array(&mut self, elements: &[Expr], pos: Pos, want: Option<&Type>, depth: usize) -> Type {
        let _ = pos;
        let count = elements.len();
        let element = match want.and_then(|ty| match ty {
            Type::Array(inner) => Some((**inner).clone()),
            _ => None,
        }) {
            Some(inner) => Some(inner),
            None => elements.first().map(|expr| self.infer(expr)),
        };

        // The block holds one word per element, so an empty block allocates no
        // bytes and the pair still carries a length of zero.
        let size = count * WORD;
        let block_slot = self.temp_slot(depth);
        let pair_slot = self.temp_slot(depth + 1);
        let done = self.label("arraydone");
        let oom = self.label("arrayoom");
        self.line(&format!("movl ${size}, %edi"));
        self.line("movl $8, %esi");
        self.line("call flint_rt_alloc");
        self.line("testq %rax, %rax");
        self.line(&format!("jz {oom}"));
        self.line(&format!("movq %rax, {block_slot}"));
        for (index, element_expr) in elements.iter().enumerate() {
            let want = element.clone();
            let _ = self.expr(element_expr, want.as_ref(), depth + 1);
            let offset = index * WORD;
            self.line(&format!("movq {block_slot}, %rcx"));
            self.line(&format!("movq %rax, {offset}(%rcx)"));
        }

        // The pair that carries the block, laid out like every other pair: the
        // base first and the length second.
        self.line("movl $16, %edi");
        self.line("movl $8, %esi");
        self.line("call flint_rt_alloc");
        self.line("testq %rax, %rax");
        self.line(&format!("jz {oom}"));
        self.line(&format!("movq %rax, {pair_slot}"));
        self.line(&format!("movq {pair_slot}, %rcx"));
        self.line(&format!("movq {block_slot}, %rax"));
        self.line("movq %rax, 0(%rcx)");
        self.line(&format!("movq ${count}, %rax"));
        self.line("movq %rax, 8(%rcx)");
        self.line(&format!("movq {pair_slot}, %rax"));
        self.line(&format!("jmp {done}"));
        self.line(&format!("{oom}:"));
        self.line("call flint_rt_out_of_memory");
        self.line(&format!("{done}:"));
        // The result is parked so an enclosing expression reads it from a
        // stable place while its own evaluation runs.
        self.line(&format!("movq %rax, {pair_slot}"));
        self.line(&format!("movq {pair_slot}, %rax"));
        Type::Array(Box::new(element.unwrap_or(Type::Never)))
    }

    /// Read one element of a block.
    ///
    /// The length travels with the block, so the read checks it before it
    /// happens. An index outside the block stops the program rather than
    /// reading whatever follows the arena.
    fn index(&mut self, object: &Expr, index: &Expr, pos: Pos, depth: usize) -> Type {
        let pair_slot = self.temp_slot(depth);
        let index_slot = self.temp_slot(depth + 1);
        let inner = match self.infer(object) {
            Type::Array(inner) => (*inner).clone(),
            _ => Type::Never,
        };

        // The pair waits in one word while its index evaluates, because an
        // index expression is itself allowed to be an array read.
        let _ = self.expr(object, None, depth);
        self.line(&format!("movq %rax, {pair_slot}"));
        let _ = self.expr(index, None, depth + 1);
        self.line(&format!("movq %rax, {index_slot}"));

        // A negative index as an unsigned number is enormous, so one unsigned
        // comparison refuses both ends at once.
        //
        // The pair's base waits in a register across the compare and the read,
        // and the index waits in another, so the length is read through the
        // base rather than loaded into a register of its own and each of the
        // two spilled words is read once rather than twice. The comparison
        // keeps the same two operands and the same branch, only in the other
        // register order, so the unsigned test means the same thing.
        self.line(&format!("movq {index_slot}, %rcx"));
        self.line(&format!("movq {pair_slot}, %rax"));
        self.line("cmpq 8(%rax), %rcx");
        let trap = self.label("indexoob");
        self.line(&format!("jae {trap}"));
        self.line("movq 0(%rax), %rax");
        self.line("movq (%rax,%rcx,8), %rax");
        let done = self.label("indexdone");
        self.line(&format!("jmp {done}"));
        self.line(&format!("{trap}:"));
        self.line("call flint_rt_index_out_of_range");
        self.line(&format!("{done}:"));
        let _ = pos;
        inner
    }

    fn record(
        &mut self,
        fields: &[Field],
        spread: Option<&Expr>,
        pos: Pos,
        want: Option<&Type>,
        depth: usize,
    ) -> Type {
        let _ = pos;
        let expected = want.map(|want| want.unaliased()).and_then(RecordLayout::of);
        let layout = match &expected {
            Some(layout) => layout.clone(),
            None => built_layout(fields, &|field| self.infer(&field.value)),
        };

        // A spread widens the block the literal allocates by whatever the base
        // holds and the literal does not name, so the offsets below are the
        // merged layout's and not the literal's own.
        //
        // An annotation is the authority on the order, because every reader of
        // the value walks the annotation's layout. Without one, the base's own
        // order leads and the literal's new fields follow it, which is the
        // order the checker infers and the reader then walks.
        let base_layout = spread
            .map(|base| self.infer(base))
            .and_then(|ty| RecordLayout::of(ty.unaliased()));
        let merged = spread.map(|base| match &expected {
            Some(layout) => layout.clone(),
            None => self.merged_layout(base, fields, base_layout.as_ref()),
        });
        // The fields the literal names, which the base's copy of them is
        // dropped from. This is the literal's own list and not the annotation's,
        // because an annotation names every field the record holds.
        let named: Vec<String> = fields.iter().map(|field| field.name.clone()).collect();
        let size = match &merged {
            Some(layout) => layout.size,
            None => layout.size,
        };
        let done = self.label("recorddone");
        let oom = self.label("recordoom");
        self.line(&format!("movl ${size}, %edi"));
        self.line("movl $8, %esi");
        self.line("call flint_rt_alloc");
        self.line("testq %rax, %rax");
        self.line(&format!("jz {oom}"));
        self.line(&format!("movq %rax, {}", self.temp_slot(depth)));

        // The base's fields are copied first, because a field the literal names
        // wins over whatever the base holds. Each one is a load from the base
        // block and a store into the new one, which is what makes the literal a
        // new value rather than a rebinding of the old.
        if let (Some(base), Some(merged)) = (spread, &merged) {
            let base_slot = self.temp_slot(depth + 1);
            let _ = self.expr(base, None, depth + 1);
            self.line(&format!("movq %rax, {base_slot}"));
            for slot in &merged.fields {
                // A field the literal names is written by the literal's own
                // loop below, so the base's copy of it is skipped.
                if named.contains(&slot.name) {
                    continue;
                }
                // The value comes from the base's own layout, because the base
                // laid its fields out its own way, and it lands at the offset
                // the merged layout names for the same field.
                let from = base_layout
                    .as_ref()
                    .and_then(|layout| layout.offset(&slot.name))
                    .unwrap_or(0);
                let to = slot.offset;
                // Load the base's value, then store it into the new block. The
                // two blocks are different, so the value is read before the new
                // block's pointer is reloaded.
                self.line(&format!("movq {base_slot}, %rcx"));
                self.line(&format!("movq {from}(%rcx), %rax"));
                self.line(&format!("movq {}, %rcx", self.temp_slot(depth)));
                self.line(&format!("movq %rax, {to}(%rcx)"));
            }
        }

        for field in fields {
            // The field type the layout carries is the type the annotation or
            // the literal itself resolved, so a nested record keeps the layout
            // its own type demands.
            let want = layout.field_type(&field.name);
            let _ = self.expr(&field.value, want, depth + 1);
            let offset = match &merged {
                Some(merged) => merged.offset(&field.name).unwrap_or(0),
                None => layout.offset(&field.name).unwrap_or(0),
            };
            self.line(&format!("movq {}, %rcx", self.temp_slot(depth)));
            self.line(&format!("movq %rax, {offset}(%rcx)"));
        }
        self.line(&format!("movq {}, %rax", self.temp_slot(depth)));
        self.line(&format!("jmp {done}"));
        self.line(&format!("{oom}:"));
        self.line("call flint_rt_out_of_memory");
        self.line(&format!("{done}:"));
        match &expected {
            Some(_) => want.cloned().unwrap_or(Type::Never),
            None => match &merged {
                Some(merged) => record_type(
                    merged
                        .fields
                        .iter()
                        .map(|slot| RecordField {
                            name: slot.name.clone(),
                            ty: slot.ty.clone(),
                        })
                        .collect(),
                ),
                None => {
                    let inferred = built_layout(fields, &|field| self.infer(&field.value));
                    let fields: Vec<RecordField> = inferred
                        .fields
                        .into_iter()
                        .map(|slot| RecordField {
                            name: slot.name,
                            ty: slot.ty,
                        })
                        .collect();
                    record_type(fields)
                }
            },
        }
    }

    /// The layout a spread builds with no annotation to follow.
    ///
    /// The base's field order is kept, because every reader of the value walks
    /// the base's layout. A field the literal names changes its type and not its
    /// position, and a field the base does not hold is appended at the end.
    fn merged_layout(
        &self,
        base: &Expr,
        fields: &[Field],
        base_layout: Option<&RecordLayout>,
    ) -> RecordLayout {
        let base_ty = self.infer(base);
        let named: Vec<String> = fields.iter().map(|field| field.name.clone()).collect();
        let _ = base_layout;
        let mut slots: Vec<FieldSlot> = Vec::new();
        for found in base_ty
            .fields()
            .map(|list| list.to_vec())
            .unwrap_or_default()
        {
            // A field the literal names keeps its position and takes the type
            // the literal resolved, so a reader at the base's offset finds the
            // literal's value.
            if named.contains(&found.name) {
                let want = fields.iter().find(|field| field.name == found.name);
                let ty = match want {
                    Some(field) => self.infer(&field.value),
                    None => found.ty.clone(),
                };
                slots.push(FieldSlot {
                    name: found.name,
                    offset: 0,
                    ty,
                });
                continue;
            }
            slots.push(FieldSlot {
                name: found.name,
                offset: 0,
                ty: found.ty,
            });
        }
        // A field the base does not hold is new, so it goes after the base's
        // own.
        for field in fields {
            let held = base_ty
                .fields()
                .map(|list| list.iter().any(|seen| seen.name == field.name))
                .unwrap_or(false);
            if !held {
                slots.push(FieldSlot {
                    name: field.name.clone(),
                    offset: 0,
                    ty: self.infer(&field.value),
                });
            }
        }
        // The merged layout answers to the same canonical order as every other
        // layout, so a value a spread built is read and compared by the same
        // offsets as one a plain literal built.
        slots.sort_by(|a, b| a.name.cmp(&b.name));
        let mut at = 0;
        for slot in &mut slots {
            slot.offset = at;
            at += WORD;
        }
        RecordLayout {
            size: slots.len() * WORD,
            fields: slots,
        }
    }

    /// The byte offset of the key inside a keyed block's element.
    ///
    /// The two keyed calls read an element's key from the field the element
    /// names `key`, and a record's fields sit at fixed offsets, so the offset is
    /// passed rather than assumed. The block is asked first and the entry
    /// second, because a block a bridge answered with is typed by the program
    /// that declared it and an entry is typed by the record literal that built
    /// it.
    fn key_offset(&self, args: &[Expr]) -> Option<usize> {
        for arg in args {
            let ty = self.infer(arg);
            let element = match ty.unaliased() {
                Type::Array(inner) => (**inner).clone(),
                other => other.clone(),
            };
            let Some(layout) = RecordLayout::of(element.unaliased()) else {
                continue;
            };
            if layout
                .fields
                .iter()
                .any(|slot| slot.name == "key" && matches!(slot.ty, Type::Str))
            {
                return layout.offset("key");
            }
        }
        None
    }

    /// A call. Arguments park in scratch words, then load into registers.
    fn call(&mut self, callee: &Expr, args: &[Expr], pos: Pos, depth: usize) -> Type {
        // The keyed calls carry one word the program did not write, and it is
        // read off the arguments' types, so it is worked out before any of them
        // is evaluated.
        let symbol = self.direct_symbol(callee);
        // Inline flint_rt_str_len(s): the answer is *(s_pair + 8), i.e. movq 8(%rax), %rax.
        if symbol.as_deref() == Some("flint_rt_str_len") && args.len() == 1 {
            // Constant folding: length of a string literal is known at compile time.
            if let Expr::Str { value, .. } = &args[0] {
                self.line(&format!("movq ${}, %rax", value.len()));
                return Type::Int;
            }
            self.expr(&args[0], None, depth);
            self.line("movq 8(%rax), %rax");
            return Type::Int;
        }
        // Inline flint_rt_fadd(a, b): SSE addition on float bits.
        if symbol.as_deref() == Some("flint_rt_fadd") && args.len() == 2 {
            self.expr(&args[0], None, depth);
            self.line("movq %rax, %xmm0");
            self.expr(&args[1], None, depth);
            self.line("movq %rax, %xmm1");
            self.line("addsd %xmm1, %xmm0");
            self.line("movq %xmm0, %rax");
            return Type::Float;
        }
        // Inline flint_rt_fsub(a, b): SSE subtraction on float bits.
        if symbol.as_deref() == Some("flint_rt_fsub") && args.len() == 2 {
            self.expr(&args[0], None, depth);
            self.line("movq %rax, %xmm0");
            self.expr(&args[1], None, depth);
            self.line("movq %rax, %xmm1");
            self.line("subsd %xmm1, %xmm0");
            self.line("movq %xmm0, %rax");
            return Type::Float;
        }
        // Inline flint_rt_fmul(a, b): SSE multiplication on float bits.
        if symbol.as_deref() == Some("flint_rt_fmul") && args.len() == 2 {
            self.expr(&args[0], None, depth);
            self.line("movq %rax, %xmm0");
            self.expr(&args[1], None, depth);
            self.line("movq %rax, %xmm1");
            self.line("mulsd %xmm1, %xmm0");
            self.line("movq %xmm0, %rax");
            return Type::Float;
        }
        // Inline flint_rt_fdiv(a, b): SSE division on float bits.
        if symbol.as_deref() == Some("flint_rt_fdiv") && args.len() == 2 {
            self.expr(&args[0], None, depth);
            self.line("movq %rax, %xmm0");
            self.expr(&args[1], None, depth);
            self.line("movq %rax, %xmm1");
            self.line("divsd %xmm1, %xmm0");
            self.line("movq %xmm0, %rax");
            return Type::Float;
        }
        // Inline flint_rt_str_at(s, i): bounds-check then load byte at ptr+i.
        if symbol.as_deref() == Some("flint_rt_str_at") && args.len() == 2 {
            self.expr(&args[0], None, depth + 2);
            self.line(&format!("movq %rax, {}", self.temp_slot(depth)));
            self.expr(&args[1], None, depth + 2);
            self.line(&format!("movq %rax, {}", self.temp_slot(depth + 1)));
            self.line(&format!("movq {}, %rax", self.temp_slot(depth)));
            self.line("movq (%rax), %r11");
            self.line("movq 8(%rax), %rax");
            self.line(&format!("movq {}, %r10", self.temp_slot(depth + 1)));
            self.line("cmpq $0, %r10");
            let oob = self.label("str_atoob");
            self.line(&format!("jl {oob}"));
            self.line("cmpq %rax, %r10");
            self.line(&format!("jge {oob}"));
            self.line("movzbq (%r11,%r10,1), %rax");
            let done = self.label("str_atdone");
            self.line(&format!("jmp {done}"));
            self.line(&format!("{oob}:"));
            self.line("call flint_rt_index_out_of_range");
            self.line(&format!("{done}:"));
            return Type::Int;
        }
        let keyed = keyed_call(callee) && symbol.is_some();
        let key_at = if keyed { self.key_offset(args) } else { None };
        let ret = match self.signature(callee) {
            Some((params, ret)) => {
                if args.len() > ARG_REGS.len() {
                    self.error(
                        CodegenCode::TooManyArguments,
                        pos,
                        format!(
                            "this call passes {} arguments, and six registers carry them",
                            args.len()
                        ),
                    );
                    return Type::Never;
                }
                for (index, arg) in args.iter().enumerate() {
                    let want = params.get(index).cloned();
                    self.expr(arg, want.as_ref(), depth + args.len());
                    self.line(&format!("movq %rax, {}", self.temp_slot(depth + index)));
                }
                ret
            }
            None => {
                for (index, arg) in args.iter().enumerate() {
                    self.expr(arg, None, depth + args.len());
                    self.line(&format!("movq %rax, {}", self.temp_slot(depth + index)));
                }
                Type::Never
            }
        };
        match symbol {
            Some(symbol) => {
                // A string argument costs two registers, because the pointer and
                // the length travel separately, so the operands are laid out in
                // order and only then given their registers.
                let expands = self.string_params(callee);
                let mut words: Vec<(usize, bool)> = Vec::new();
                for (index, arg) in args.iter().enumerate() {
                    words.push((index, false));
                    if expands.contains(&index) {
                        let _ = arg;
                        words.push((index, true));
                    }
                }
                // The offset travels after every word the program wrote. An
                // element whose type names no single string field has no key to
                // read, and a block of such records is refused rather than read
                // as if the first word held a pointer.
                if keyed {
                    match key_at {
                        Some(offset) => {
                            let parked = self.temp_slot(depth + args.len());
                            self.line(&format!("movq ${offset}, %rax"));
                            self.line(&format!("movq %rax, {parked}"));
                            words.push((args.len(), false));
                        }
                        None => {
                            self.error(
                                CodegenCode::KeyedBlockNeedsAKey,
                                pos,
                                format!(
                                    "`{symbol}` reads a key from a record's string field, and this block's element holds {}",
                                    "and its element names no `key` field"
                                ),
                            );
                            return Type::Never;
                        }
                    }
                }
                if words.len() > ARG_REGS.len() {
                    self.error(
                        CodegenCode::TooManyArguments,
                        pos,
                        format!(
                            "`{}` wants {} words of arguments, and six registers carry them",
                            symbol,
                            words.len()
                        ),
                    );
                }
                let inlined = inline_body(&self.inlinable, self.program, callee);
                let answer_is_the_body = inlined
                    .as_ref()
                    .map(|(params, _, _)| params.len() == args.len())
                    .unwrap_or(false);
                if !answer_is_the_body {
                    for (register, (index, is_length)) in words.iter().enumerate() {
                        let reg = ARG_REGS[register];
                        if *is_length {
                            self.line(&format!("movq {}, %r11", self.temp_slot(depth + index)));
                            self.line(&format!("movq 8(%r11), {reg}"));
                        } else if expands.contains(index) {
                            self.line(&format!("movq {}, %r11", self.temp_slot(depth + index)));
                            self.line(&format!("movq (%r11), {reg}"));
                        } else {
                            self.line(&format!("movq {}, {reg}", self.temp_slot(depth + index)));
                        }
                    }
                }
                if let Some((params, ret_ty, body)) = inlined {
                    if params.len() == args.len() {
                        // Each argument is already parked in the word its
                        // parameter would have occupied, so the body reads the
                        // arguments where they sit and answers in %rax. No call,
                        // no frame, and no epilogue to escape through.
                        let param_tys: Vec<Type> = params
                            .iter()
                            .map(|param| self.resolve(&param.ty, false))
                            .collect();
                        let answer_ty = match ret_ty {
                            Some(ret) => self.resolve(ret, false),
                            None => Type::Unit,
                        };
                        let direct = single_return_value(body);
                        self.scopes.push(HashMap::new());
                        for (index, param) in params.iter().enumerate() {
                            let offset = self.temp_offset(depth + index);
                            if let Some(text) = &param.name {
                                self.scopes.last_mut().expect("a scope is open").insert(
                                    text.clone(),
                                    Binding::Local {
                                        frames: 0,
                                        offset,
                                        ty: param_tys[index].clone(),
                                    },
                                );
                            }
                        }
                        // A body of one returned expression needs no region end,
                        // because its value is the answer and nothing jumps. Any
                        // other shape gets a label its returns aim at, and the
                        // label is written once the body is down.
                        if let Some(value) = direct {
                            let _ = self.expr(value, Some(&answer_ty), depth + args.len());
                        } else {
                            // Any other shape runs its own control flow, so its
                            // returns are aimed at the end of this region rather
                            // than at the frame of the function they sit in.
                            let end = self.label("inlineend");
                            let previous = self.inline_end.replace(end.clone());
                            let _ = self.expr(body, Some(&answer_ty), depth + args.len());
                            self.inline_end = previous;
                            self.line(&format!("{end}:"));
                        }
                        self.scopes.pop();
                    } else {
                        self.line(&format!("call {symbol}"));
                    }
                } else {
                    self.line(&format!("call {symbol}"));
                }
            }
            None => {
                let _ = self.expr(callee, None, depth + args.len());
                self.line("movq %rax, %r11");
                for (index, reg) in ARG_REGS.iter().enumerate().take(args.len()) {
                    self.line(&format!("movq {}, {reg}", self.temp_slot(depth + index)));
                }
                self.line("call *%r11");
            }
        }
        ret
    }

    /// The parameter types and the return type a callee names.
    fn signature(&self, callee: &Expr) -> Option<(Vec<Type>, Type)> {
        signature_in(&self.scopes, callee)
    }

    /// The positions of the arguments a named bridge expands, where a Flint
    /// string becomes the two words that carry it.
    fn string_params(&self, callee: &Expr) -> Vec<usize> {
        let Expr::Var { name, .. } = callee else {
            return Vec::new();
        };
        match self.lookup(name) {
            Some(Binding::Extern { string_params, .. }) => string_params.clone(),
            _ => Vec::new(),
        }
    }

    /// The symbol a plain callee names, when the call can be direct.
    fn direct_symbol(&self, callee: &Expr) -> Option<String> {
        let Expr::Var { name, .. } = callee else {
            return None;
        };
        match self.lookup(name)? {
            Binding::Fn { symbol, .. } => Some(symbol),
            Binding::Extern { name, .. } => Some(name),
            Binding::Local { .. } | Binding::Global { .. } => None,
        }
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        lookup_in(&self.scopes, name)
    }

    /// The type an expression produces, for the decisions that need a type
    /// before a value exists.
    fn infer(&self, expr: &Expr) -> Type {
        self.infer_in(expr, &self.scopes)
    }

    /// The same walk against the scopes as they stand inside one block.
    fn infer_in(&self, expr: &Expr, scopes: &[HashMap<String, Binding>]) -> Type {
        match expr {
            Expr::Int { .. } => Type::Int,
            Expr::Float { .. } => Type::Float,
            Expr::Bool { .. } => Type::Bool,
            Expr::Str { .. } => Type::Str,
            Expr::None { .. } => Type::Option(Box::new(Type::Never)),
            Expr::Some { value, .. } => Type::Option(Box::new(self.infer_in(value, scopes))),
            Expr::Match { subject, arms, .. } => {
                let _ = self.infer_in(subject, scopes);
                for arm in arms {
                    let _ = self.infer_in(&arm.body, scopes);
                }
                Type::Unit
            }
            Expr::Var { name, .. } => match lookup_in(scopes, name) {
                Some(binding) => binding.ty().cloned().unwrap_or(Type::Never),
                None => Type::Never,
            },
            Expr::Unary { op, operand, .. } => match op {
                // A negation answers with the type it reads, so a float
                // negates a float.
                UnOp::Neg => {
                    let read = self.infer_in(operand, scopes);
                    if read == Type::Float {
                        Type::Float
                    } else {
                        Type::Int
                    }
                }
                UnOp::Not => Type::Bool,
            },
            // Adding two strings builds a third one, so the answer depends on
            // the operands and not only on the operator.
            //
            // The left operand's type is read once and held. A walk that reads
            // it again for every shape is exponential on a tree that leans
            // left: a thousand additions took the shape of two thousand walks,
            // and then two million, and then the program never ended. The
            // right operand's type is read only when the left one says the
            // operator may have an answer of its own.
            Expr::Binary { op, lhs, rhs, .. } => {
                let left = self.infer_in(lhs, scopes);
                match op {
                    BinOp::Add if left == Type::Str => {
                        if self.infer_in(rhs, scopes) == Type::Str {
                            Type::Str
                        } else {
                            Type::Int
                        }
                    }
                    // A float's arithmetic answers a float, so an expression
                    // built from two floats is one. Without this the emitter
                    // read the bits of two computed floats and compared them
                    // as integers, which answers for the bits and not for the
                    // numbers.
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div
                        if left == Type::Float =>
                    {
                        if self.infer_in(rhs, scopes) == Type::Float {
                            Type::Float
                        } else {
                            Type::Int
                        }
                    }
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => Type::Int,
                    _ => Type::Bool,
                }
            }
            Expr::Call { callee, .. } => match signature_in(scopes, callee) {
                Some((_, ret)) => ret,
                None => Type::Never,
            },
            Expr::Array { elements, .. } => {
                let first = match elements.first() {
                    Some(expr) => self.infer_in(expr, scopes),
                    None => Type::Never,
                };
                Type::Array(Box::new(first))
            }
            // An index answers with the type every element holds.
            Expr::Index { object, .. } => match self.infer_in(object, scopes) {
                Type::Array(inner) => (*inner).clone(),
                _ => Type::Never,
            },
            Expr::FieldAccess { object, name, .. } => {
                let ty = self.infer_in(object, scopes);
                RecordLayout::of(ty.unaliased())
                    .and_then(|layout| layout.field_type(name).cloned())
                    .unwrap_or(Type::Never)
            }
            Expr::Record { fields, spread, .. } => {
                // A spread answers with the base's fields, minus the ones the
                // literal names, and then the literal's own, in the base's
                // order. That order is the layout the emitter builds.
                match spread {
                    Some(base) => {
                        let base_ty = self.infer_in(base, scopes);
                        let named: Vec<String> =
                            fields.iter().map(|field| field.name.clone()).collect();
                        let mut slots: Vec<FieldSlot> = base_ty
                            .fields()
                            .map(|found| found.to_vec())
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|field| !named.contains(&field.name))
                            .map(|field| FieldSlot {
                                name: field.name,
                                offset: 0,
                                ty: field.ty,
                            })
                            .collect();
                        for field in fields {
                            slots.push(FieldSlot {
                                name: field.name.clone(),
                                offset: 0,
                                ty: self.infer_in(&field.value, scopes),
                            });
                        }
                        let layout = RecordLayout {
                            size: slots.len() * WORD,
                            fields: slots,
                        };
                        layout.as_type()
                    }
                    None => {
                        built_layout(fields, &|field| self.infer_in(&field.value, scopes)).as_type()
                    }
                }
            }
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let _ = self.infer_in(cond, scopes);
                let then_ty = self.infer_in(then_branch, scopes);
                match else_branch {
                    Some(branch) => self.infer_in(branch, scopes),
                    None if then_ty == Type::Never => Type::Never,
                    None => Type::Unit,
                }
            }
            Expr::Block { stmts, .. } => self.infer_in_block(stmts, scopes),
        }
    }

    /// Infer the type of a block, whose `let` bindings a later statement sees.
    fn infer_in_block(&self, stmts: &[Stmt], outer: &[HashMap<String, Binding>]) -> Type {
        let mut scopes: Vec<HashMap<String, Binding>> = outer.to_vec();
        scopes.push(HashMap::new());
        let mut last = Type::Unit;
        for (index, stmt) in stmts.iter().enumerate() {
            let is_last = index + 1 == stmts.len();
            match stmt {
                Stmt::Assert { .. } => {}
                Stmt::Let { name, ty, init, .. } => {
                    let got = self.infer_in(init, &scopes);
                    let bound = ty.as_ref().map(|ty| self.resolve_pure(ty)).unwrap_or(got);
                    scopes.last_mut().expect("a scope is open").insert(
                        name.clone(),
                        Binding::Local {
                            frames: 0,
                            offset: 0,
                            ty: bound,
                        },
                    );
                    last = Type::Unit;
                }
                Stmt::Return { value, .. } => {
                    last = value
                        .as_ref()
                        .map_or(Type::Unit, |value| self.infer_in(value, &scopes));
                    if is_last {
                        return Type::Never;
                    }
                }
                Stmt::LetSome { name, init, .. } => {
                    // The name reads as the payload the initializer answers
                    // with, which is what the statements that follow infer.
                    let got = self.infer_in(init, &scopes);
                    let payload = match got {
                        Type::Option(inner) => (*inner).clone(),
                        other => other,
                    };
                    scopes.last_mut().expect("a scope is open").insert(
                        name.clone(),
                        Binding::Local {
                            frames: 0,
                            offset: 0,
                            ty: payload,
                        },
                    );
                    last = Type::Unit;
                }
                Stmt::Expr(expr) => last = self.infer_in(expr, &scopes),
                // A loop binds its counter as an int in the block's scope.
                Stmt::For { name, body, .. } => {
                    scopes.last_mut().expect("a scope is open").insert(
                        name.clone(),
                        Binding::Local {
                            frames: 0,
                            offset: 0,
                            ty: Type::Int,
                        },
                    );
                    let _ = self.infer_in(body, &scopes);
                    last = Type::Unit;
                }
                // A while binds no name: the condition reads the names around
                // it and the body adds to them, so the block infers against
                // the scope it already has.
                Stmt::While { body, .. } => {
                    let _ = self.infer_in(body, &scopes);
                    last = Type::Unit;
                }
                Stmt::FnDecl {
                    name,
                    params,
                    ret,
                    body,
                    ..
                } => {
                    let params_ty: Vec<Type> = params
                        .iter()
                        .map(|param| self.resolve_pure(&param.ty))
                        .collect();
                    let ret_ty = match ret {
                        Some(ret) => self.resolve_pure(ret),
                        None => Type::Unit,
                    };
                    scopes.last_mut().expect("a scope is open").insert(
                        name.clone(),
                        Binding::Fn {
                            symbol: String::new(),
                            ty: Type::function(params_ty, ret_ty),
                        },
                    );
                    last = Type::Unit;
                    let _ = body;
                }
                // A \ is replaced before anything emits against it.
                Stmt::Use { .. } => {}
                Stmt::TypeAlias { .. } => {}
            }
        }
        last
    }

    /// Resolve a type expression without recording anything.
    fn resolve_pure(&self, ty: &TypeExpr) -> Type {
        resolve_pure_free(ty, &self.aliases)
    }

    /// The type a bridge entry spells, read as a type expression.
    ///
    /// Most entries name a builtin shape, and two name one the plain name
    /// grammar cannot spell. Reading them as source keeps one spelling for one
    /// type, so `[string]` in a table entry means what it means in a program.
    fn builtin(&self, name: &str) -> Option<Type> {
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

    /// The type of the subject a match runs on, with its bindings resolved.
    fn infer_in_match(&self, subject: &Expr) -> Type {
        // Every scope the match sits in resolves the subject, which is what
        // lets it name a top-level binding.
        self.infer_in(subject, &self.scopes)
    }

    /// Resolve a type annotation against the aliases in source order.
    fn resolve(&mut self, ty: &TypeExpr, report: bool) -> Type {
        match ty {
            TypeExpr::Array { inner, .. } => Type::Array(Box::new(self.resolve(inner, report))),
            TypeExpr::Option { inner, .. } => Type::Option(Box::new(self.resolve(inner, report))),
            TypeExpr::Transient { inner, .. } => {
                Type::Transient(Box::new(self.resolve(inner, report)))
            }
            TypeExpr::Name { name, pos } => match self.builtin(name) {
                Some(builtin) => builtin,
                None if self.resolving.iter().any(|open| open == name) => {
                    // A placeholder whose body is never read, replaced when
                    // the declaration is joined to itself.
                    Type::Alias {
                        name: name.clone(),
                        body: Arc::new(flint_check::types::AliasBody::default()),
                    }
                }
                None => match self.aliases.get(name) {
                    Some(found) => found.clone(),
                    None => {
                        if report {
                            self.error(
                                CodegenCode::UnknownTypeName,
                                *pos,
                                format!("`{name}` is not a type name"),
                            );
                        }
                        Type::Never
                    }
                },
            },
            TypeExpr::Record { fields, pos } => {
                let mut resolved: Vec<RecordField> = Vec::new();
                let mut failed = false;
                for field in fields {
                    let known = match &field.ty {
                        TypeExpr::Name {
                            name,
                            pos: field_pos,
                        } => {
                            let builtin = self.builtin(name).is_some();
                            let alias = self.aliases.contains_key(name);
                            if !builtin && !alias {
                                if report {
                                    self.error(
                                        CodegenCode::RecordAliasUnresolved,
                                        *field_pos,
                                        format!(
                                            "field `{}` names `{name}`, and no alias declares it",
                                            field.name
                                        ),
                                    );
                                }
                                failed = true;
                                continue;
                            }
                            true
                        }
                        _ => true,
                    };
                    if !known {
                        continue;
                    }
                    let field_ty = self.resolve(&field.ty, report);
                    if resolved.iter().any(|seen| seen.name == field.name) {
                        continue;
                    }
                    resolved.push(RecordField {
                        name: field.name.clone(),
                        ty: field_ty,
                    });
                }
                let _ = pos;
                if failed {
                    return Type::Never;
                }
                record_type(resolved)
            }
            TypeExpr::Fn { params, ret, .. } => {
                let mut param_types = Vec::new();
                for param in params {
                    param_types.push(self.resolve(&param.ty, report));
                }
                let ret_ty = match ret {
                    Some(ret) => self.resolve(ret, report),
                    None => Type::Unit,
                };
                Type::function(param_types, ret_ty)
            }
        }
    }

    /// A static string pair: the pointer to the bytes, then the length.
    /// The pair in read-only memory that holds a float's bits, emitted once per
    /// distinct value.
    fn float_pair(&mut self, bits: u64) -> String {
        if let Some(name) = self
            .float_pairs
            .iter()
            .find(|(existing, _)| *existing == bits)
        {
            return name.1.clone();
        }
        let name = format!(".Lfloat_{}", self.float_pairs.len());
        self.float_pairs.push((bits, name.clone()));
        self.rodata
            .push_str(&format!("{name}:\n    .quad {bits}\n"));
        name
    }

    fn string_pair(&mut self, value: &str) -> String {
        let index = self.id;
        self.id += 1;
        let label = format!(".Lstr_{index}");
        let bytes = format!(".Lstr_{index}_bytes");
        self.rodata.push_str(&format!("{label}:\n"));
        self.rodata.push_str(&format!("    .quad {bytes}\n"));
        self.rodata
            .push_str(&format!("    .quad {}\n", value.len()));
        self.rodata.push_str(&format!("{bytes}:\n"));
        self.rodata.push_str("    .ascii \"");
        for byte in value.bytes() {
            match byte {
                // The assembler reads escape sequences in its string
                // directives, so both the quote and the backslash that starts
                // an escape have to be doubled.
                b'"' => self.rodata.push_str("\\\""),
                b'\\' => self.rodata.push_str("\\\\"),
                0x20..=0x7e => self.rodata.push(byte as char),
                _ => self.rodata.push_str(&format!("\\{byte:03o}")),
            }
        }
        self.rodata.push_str("\"\n");
        label
    }
}

/// Lay out the fields of a literal in the order the literal writes them.
fn built_layout(fields: &[Field], typed: &dyn Fn(&Field) -> Type) -> RecordLayout {
    let mut slots: Vec<FieldSlot> = fields
        .iter()
        .map(|field| FieldSlot {
            name: field.name.clone(),
            offset: 0,
            ty: typed(field),
        })
        .collect();
    // The order a literal spells its fields in is not the order a reader walks.
    // A comparison reads one descriptor and applies each offset to both blocks,
    // so two values of one type must hold their fields at the same offsets, and
    // the name is the one order a declaration, a literal, and a comparator all
    // agree on.
    slots.sort_by(|a, b| a.name.cmp(&b.name));
    for (index, slot) in slots.iter_mut().enumerate() {
        slot.offset = index * WORD;
    }
    RecordLayout {
        size: slots.len() * WORD,
        fields: slots,
    }
}

/// A memory or immediate operand moves into a register, and immediately copies
/// on to a second register, so the first move can carry the operand straight to
/// its reader.
///
/// The fold holds only when the third line writes `%rax`, because a move whose
/// destination is read later is not dead. A `movq {slot}, %rax` followed by
/// `movq %rax, %r13` is kept: that is a heap pointer parked for a string pair,
/// and `%rax` still names the pair when the pair's words are read.
fn fold_load_through_rax(lines: &[&str], i: usize) -> Option<Vec<String>> {
    let first = lines[i].trim_start();
    let second = lines.get(i + 1)?.trim_start();
    let after = lines.get(i + 2)?;
    let source = first.strip_prefix("movq ")?.strip_suffix(", %rax")?;
    if !is_operand(source) {
        return None;
    }
    let register = second.strip_prefix("movq %rax, ")?;
    if !is_register(register) {
        return None;
    }
    if register == "%rax" {
        return None;
    }
    if !writes_register(after, "%rax") {
        return None;
    }
    Some(vec![format!("    movq {source}, {register}")])
}

/// A left operand parks in a register, copies to another register, and that
/// register copies on. The middle register is dead between the two moves, so
/// the first move can go straight to the final register.
///
/// `movq %rax, %rbx; movq %rbx, %rcx` becomes `movq %rax, %rcx`. The fold
/// holds only when %rbx is not read after the second move, because the fold
/// leaves %rbx holding its old value instead of %rax's value.
fn fold_copy_coalesce(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (source, middle) = split_movq(first)?;
    if !is_register(source) || !is_register(middle) {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let (middle2, dest) = split_movq(second)?;
    if middle != middle2 || source == dest {
        return None;
    }
    if register_read_later(lines, i + 2, middle) {
        return None;
    }
    Some((vec![format!("    movq {source}, {dest}")], 2))
}

/// `movq %src, %dst; movq slot, %dst` deletes the first store when %dst is
/// overwritten by the second before being read. The second store completely
/// replaces the value in %dst, so the first is dead regardless of what %src held.
fn fold_dead_reg_store(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (source, middle) = split_movq(first)?;
    if !is_register(source) || !is_register(middle) {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let (slot2, dest2) = split_movq(second)?;
    if middle != dest2 || !is_frame_slot(slot2) {
        return None;
    }
    Some((vec![format!("    movq {slot2}, {dest2}")], 2))
}

/// `movq %rax, slot; movq slot, %reg` becomes `movq %rax, %reg`.
fn fold_store_load(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (source, slot) = split_movq(first)?;
    if !is_frame_slot(slot) || !is_register(source) {
        return None;
    }
    // Find the next load from `slot`. Before that, nothing may write to `slot`
    // or to `source`. After the load, `slot` must not be read again before
    // being written: the fold removes the store, so a later read would get
    // stale data.
    let mut j = i + 1;
    let mut load_at = None;
    while j < lines.len() {
        let line = lines[j].trim_start();
        if let Some((slot2, dest)) = split_movq(line) {
            if dest == slot {
                // A store to the slot clobbers it before we can load.
                return None;
            }
            if slot2 == slot {
                // A read from the slot.
                if load_at.is_some() {
                    // The slot is read twice: the store is needed.
                    return None;
                }
                load_at = Some(j);
            } else if dest == source {
                // A write to the source register clobbers it.
                return None;
            }
        } else if writes_register(line, source) {
            // A non-movq instruction writes to source register, clobbering it.
            return None;
        } else if reads_slot(line, slot) {
            // A non-movq instruction reads the slot (e.g. cmpq slot, %rax).
            if load_at.is_some() {
                // The slot is read after the load: the store is needed.
                return None;
            }
            // A read before the load doesn't matter.
        } else if writes_slot(line, slot) {
            // A write to the slot clobbers it before we can load.
            return None;
        } else if line.starts_with("call ") {
            // A call clobbers caller-saved registers, potentially including
            // source.
            return None;
        }
        j += 1;
    }
    let j = load_at?;
    // After the load, scan for any read of the slot before a write.
    for line in lines.iter().skip(j + 1) {
        let line = line.trim_start();
        if reads_slot(line, slot) {
            return None;
        }
        if writes_slot(line, slot) {
            break;
        }
    }
    let second = lines.get(j)?.trim_start();
    let (slot2, dest) = split_movq(second)?;
    if slot != slot2 || !is_register(dest) {
        return None;
    }
    Some((vec![format!("    movq {source}, {dest}")], 2))
}

/// `movq $0, %reg; ...`  →  delete (arithmetic identity)
/// `subq $0, %reg`       → delete
/// `imulq $1, %reg`      → delete
/// `imulq $2, %reg`      → shlq $1, %reg
/// `imulq $0, %reg`      → movq $0, %reg
/// `imulq $-1, %reg`     → negq %reg
/// `orq $0, %reg`        → delete
/// `orq $-1, %reg`       → movq $-1, %reg
/// `xorq $0, %reg`       → delete
/// `xorq $-1, %reg`      → notq %reg
/// `andq $0, %reg`       → movq $0, %reg
/// `andq $-1, %reg`      → delete
fn fold_arith_identity(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (op, rest) = first.split_once(' ')?;
    let (operand, dest) = rest.split_once(',')?;
    let imm = operand.strip_prefix('$')?;
    let value: i64 = imm.parse().ok()?;
    let dest = dest.trim();
    match op {
        "addq" => {
            if value == 0 && operand == dest {
                return Some((vec![], 1));
            }
        }
        "subq" => {
            if value == 0 && operand == dest {
                return Some((vec![], 1));
            }
        }
        "imulq" => {
            if value == 1 && operand == dest {
                return Some((vec![], 1));
            }
            if value == 2 && operand == dest {
                return Some((vec![format!("    shlq $1, {dest}")], 1));
            }
            if value == 0 && operand == dest {
                return Some((vec![format!("    movq $0, {dest}")], 1));
            }
            if value == -1 && operand == dest {
                return Some((vec![format!("    negq {dest}")], 1));
            }
        }
        "orq" => {
            if value == 0 && operand == dest {
                return Some((vec![], 1));
            }
            if value == -1 && operand == dest {
                return Some((vec![format!("    movq $-1, {dest}")], 1));
            }
        }
        "xorq" => {
            if value == 0 && operand == dest {
                return Some((vec![], 1));
            }
            if value == -1 && operand == dest {
                return Some((vec![format!("    notq {dest}")], 1));
            }
        }
        "andq" => {
            if value == 0 && operand == dest {
                return Some((vec![format!("    movq $0, {dest}")], 1));
            }
            if value == -1 && operand == dest {
                return Some((vec![], 1));
            }
        }
        _ => return None,
    }
    None
}

/// True when `line` reads from the memory `slot` (e.g. `cmpq slot, %rax`).
fn reads_slot(line: &str, slot: &str) -> bool {
    let Some((opcode, rest)) = line.trim_start().split_once(' ') else {
        return false;
    };
    if opcode.starts_with('j') || matches!(opcode, "cmpq" | "testq" | "testb") {
        return false;
    }
    match opcode {
        "movq" | "movl" | "movzbq" | "movzbl" | "leaq" | "movabsq"
        | "addq" | "subq" | "imulq" | "andq" | "orq" | "xorq" => {
            rest.split_once(", ").map(|(s, _)| s == slot).unwrap_or(false)
        }
        _ => false,
    }
}

/// True when `line` writes to the memory `slot` (e.g. `movq %rax, slot`).
fn writes_slot(line: &str, slot: &str) -> bool {
    let Some((opcode, rest)) = line.trim_start().split_once(' ') else {
        return false;
    };
    if opcode.starts_with('j') || matches!(opcode, "cmpq" | "testq" | "testb") {
        return false;
    }
    match opcode {
        "movq" | "movl" | "movzbq" | "movzbl" | "leaq" | "movabsq" => {
            rest.split_once(", ").map(|(_, d)| d == slot).unwrap_or(false)
        }
        "addq" | "subq" | "imulq" | "incq" | "decq" | "andq" | "orq" | "xorq" => {
            rest.contains(slot)
        }
        _ => false,
    }
}

/// `movq $0, %reg` is the same as `xorq %reg, %reg`: one byte shorter, and the
/// CPU recognizes it as a zero idiom that does not depend on the old value.
fn fold_zero_idiom(line: &str) -> Option<String> {
    let rest = line.strip_prefix("movq $0, ")?;
    if is_register(rest) {
        Some(format!("    xorq {rest}, {rest}"))
    } else {
        None
    }
}
///
/// `cmpq mem, reg` is the same comparison as loading the memory into a scratch
/// register and comparing the register. The scratch register is dead at the
/// compare, so the only thing that decides the fold is whether the next line
/// still reads it, which is what this checks.
/// A memory operand is an offset from a register, never a bare register and
/// never an immediate, because a compare encodes a sign-extended 32-bit
/// immediate only.
fn is_memory(operand: &str) -> bool {
    let Some(open) = operand.find('(') else {
        return false;
    };
    let Some(close) = operand.find(')') else {
        return false;
    };
    open < close && operand[close + 1..].is_empty() && operand[..open].parse::<i64>().is_ok()
}

/// A word in this function's own frame, whose contents nothing else can name.
///
/// A dereference is not one: `0(%rax)` is shared memory, and a store through
/// another pointer changes it between two loads, so the second load is not
/// redundant. Restricting the fold to the frame keeps the assumption that
/// nothing wrote the word, which is the whole basis for deleting a load.
fn is_frame_slot(operand: &str) -> bool {
    is_memory(operand) && (operand.ends_with("(%rbp)") || operand.ends_with("(%rsp)"))
}

fn is_operand(operand: &str) -> bool {
    is_memory(operand) || operand.starts_with('$')
}

/// A machine register, and not a memory operand: `movq mem, mem` assembles to
/// nothing, so a fold that would produce one has to be refused.
fn is_register(text: &str) -> bool {
    if let Some(rest) = text.strip_prefix('%') {
        return !rest.contains('(') && !rest.contains(',');
    }
    false
}

fn split_movq(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("movq ")?;
    let (source, destination) = rest.split_once(", ")?;
    Some((source, destination))
}

fn split_cmpq(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("cmpq ")?;
    let (left, right) = rest.split_once(", ")?;
    Some((left, right))
}

/// True when the line writes the register, so a value in it is dead.
fn writes_register(line: &str, register: &str) -> bool {
    let Some((opcode, rest)) = line.trim_start().split_once(' ') else {
        return false;
    };
    if opcode.starts_with('j') || matches!(opcode, "cmpq" | "testq" | "testb") {
        return false;
    }
    match opcode {
        "movq" | "movl" | "movzbq" | "movzbl" | "leaq" | "movabsq" => {
            rest.split_once(", ").map(|(_, d)| d) == Some(register)
        }
        "addq" | "subq" | "imulq" | "andq" | "orq" | "xorq" | "incq" | "decq"
        | "negq" | "shlq" | "shrq" | "sarq" | "idivq" | "cqto" | "cltq"
        | "pushq" | "popq" => rest.contains(register),
        _ => false,
    }
}

/// True when the line reads the register, so a value in it is still live.
fn reads_register(line: &str, register: &str) -> bool {
    let Some((opcode, rest)) = line.trim_start().split_once(' ') else {
        return false;
    };
    if opcode.starts_with('j') {
        return false;
    }
    match opcode {
        "cmpq" | "testq" | "testb" => true,
        "movq" | "movl" | "movzbq" | "movzbl" | "leaq" | "movabsq" => {
            rest.split_once(", ").map(|(s, _)| s.contains(register))
                .unwrap_or(false)
        }
        "addq" | "subq" | "imulq" | "andq" | "orq" | "xorq" | "incq" | "decq"
        | "negq" | "idivq" | "shlq" | "shrq" | "sarq" => true,
        _ => false,
    }
}

/// A string argument loads its pair pointer twice, because a string is two
/// words and the emitter reloads the base for each one.
///
/// The second load reads the same slot into the same register, and the line
/// between them writes neither the register nor the slot, so the register still
/// names the same pair. Deleting the second load leaves both word reads pointed
/// at the same block.
///
/// What the check refuses: a `call` between the two loads, which clobbers the
/// register because it is caller-saved, and any line that writes either the
/// register or the slot, which would make the second load read something else.
fn repeated_pair_load(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (slot, held) = split_movq(first)?;
    if !is_frame_slot(slot) {
        return None;
    }
    let mut j = i + 1;
    while j < lines.len() {
        let between = lines[j].trim_start();
        if between == format!("movq {slot}, {held}") {
            let mut out = vec![lines[i].to_string()];
            out.extend(lines[i + 1..j].iter().map(|l| l.to_string()));
            return Some((out, j + 1 - i));
        }
        if between.starts_with("call ") {
            return None;
        }
        // A label or an unconditional jump ends the block, so a load past one is
        // the entry to a different block that a jump reaches, and deleting it
        // takes the register away from every path that arrives there.
        if between.ends_with(':') || between.starts_with("jmp ") {
            return None;
        }
        if writes_register(between, held) || writes_slot(between, slot) {
            return None;
        }
        j += 1;
        if j - i > 4 {
            return None;
        }
    }
    None
}

/// A cursor counts up in a slot by way of a register, and `incq` takes a memory
/// operand, so the two moves around the increment go.
fn fold_loop_tail(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (slot, held) = split_movq(first)?;
    if !is_memory(slot) {
        return None;
    }
    if lines.get(i + 1)?.trim_start() != format!("incq {held}") {
        return None;
    }
    let third = lines.get(i + 2)?.trim_start();
    let (source, destination) = split_movq(third)?;
    if source != held || destination != slot {
        return None;
    }
    Some((vec![format!("    incq {slot}")], 3))
}

/// True when the line writes the memory operand, so a value in it is not the
/// one a later load would read.
/// before something writes it again. The scratch word is reused at several
/// expression depths, so "nothing ever reads it again" refuses almost
/// everything; "not read before the next write" is the check that describes the
/// fact.
fn park_reload(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let second = lines.get(i + 1)?.trim_start();
    let (source, slot) = split_movq(first)?;
    if !is_memory(slot) {
        return None;
    }
    let (reloaded, destination) = split_movq(second)?;
    if reloaded != slot {
        return None;
    }
    if source == destination {
        return Some((vec![lines[i].to_string()], 2));
    }
    if live_until_written(lines, i + 2, slot) {
        return None;
    }
    Some((vec![format!("    movq {source}, {destination}")], 2))
}

/// A store to a frame slot is immediately overwritten by another store to the
/// same slot, so the first store never reads and is dead.
fn fold_dead_store(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let (_source, slot) = split_movq(first)?;
    if !is_frame_slot(slot) {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let (_source2, slot2) = split_movq(second)?;
    if slot != slot2 {
        return None;
    }
    // First store is dead: the slot is overwritten before any read.
    Some((vec![second.to_string()], 2))
}

/// True when some line reads the slot before any line writes it, so the value
/// parked in it is still expected.
///
/// Every mention of the slot counts as a read except a move whose destination
/// is the slot, which is what redefines it. An earlier version of this check
/// looked only at `movq` and at the arithmetic family, so a `cmpq` against the
/// slot was invisible and the slot read as dead: the store went away and the
/// compare then read a word nothing had written.
fn live_until_written(lines: &[&str], from: usize, slot: &str) -> bool {
    for line in lines.iter().skip(from) {
        let line = line.trim_start();
        if line.starts_with(".globl") || line.starts_with(".section") {
            return false;
        }
        if movq_destination(line) == Some(slot) {
            return false;
        }
        if line.contains(slot) {
            return true;
        }
    }
    false
}


fn movq_destination(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("movq ")?;
    let (_, destination) = rest.split_once(", ")?;
    Some(destination)
}

/// A constant reaches a compare through two moves, and a compare takes a
/// sign-extended immediate in one instruction.
///
/// The emitter writes the constant into `%rax`, copies it to the register the
/// compare reads, loads the other side from its slot, and compares. That is four
/// instructions for one comparison, and `cmpq $2, {slot}` is the same comparison
/// in one. This runs before the copy fold, because the copy is the second of the
/// four and folding it alone leaves the constant still detouring through a
/// register.
///
/// The immediate gate is the one that matters: `cmpq` encodes a signed 32-bit
/// immediate, so a constant wider than that is load-bearing in its register and
/// folding it produces an operand the assembler refuses.
///
/// The register the slot was loaded into must be dead, because the fold removes
/// the load that wrote it.
fn fold_immediate_compare(lines: &[&str], i: usize) -> Option<Vec<String>> {
    let first = lines[i].trim_start();
    let immediate = first.strip_prefix("movq ")?.strip_suffix(", %rax")?;
    if !fits_in_signed_32(immediate) {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let held = second.strip_prefix("movq %rax, ")?;
    if !is_register(held) || held == "%rax" {
        return None;
    }
    let third = lines.get(i + 2)?.trim_start();
    let (slot, loaded) = split_movq(third)?;
    if !is_memory(slot) {
        return None;
    }
    let fourth = lines.get(i + 3)?.trim_start();
    let (left, right) = split_cmpq(fourth)?;
    if left != held || right != loaded {
        return None;
    }
    if register_read_later(lines, i + 4, loaded) {
        return None;
    }
    Some(vec![format!("    cmpq {immediate}, {slot}")])
}

/// A signed 32-bit immediate, the width `cmpq` encodes.
fn fits_in_signed_32(text: &str) -> bool {
    let Some(digits) = text.strip_prefix('$') else {
        return false;
    };
    match digits.parse::<i64>() {
        Ok(value) => (-2147483648..=2147483647).contains(&value),
        Err(_) => false,
    }
}

/// True when some later line reads the register before any line writes it, so
/// the value in it is still expected.
fn register_read_later(lines: &[&str], from: usize, register: &str) -> bool {
    for line in lines.iter().skip(from) {
        let line = line.trim_start();
        if writes_register(line, register) {
            return false;
        }
        if reads_register(line, register) {
            return true;
        }
    }
    false
}

/// A constant moves into a register so an arithmetic operation can read it, and
/// an arithmetic operation takes a sign-extended immediate in one instruction.
///
/// The emitter writes `movq $1, %rcx`, loads the other side from its slot, and
/// subtracts. That is three instructions for one subtraction, and
/// `movq {slot}, %rax` followed by `subq $1, %rax` is the same subtraction in
/// two. This is the arithmetic half of the compare fold, and it is worth more
/// than the compare fold was: the fib workload spends 4.55 percent of its
/// executed instructions in this shape where the corpus spends 0.59 percent.
///
/// The same immediate gate as the compare fold applies: `addq`, `subq`,
/// `imulq`, `andq`, `orq` and `xorq` all encode a signed 32-bit immediate, and a
/// constant wider than that is load-bearing in its register.
///
/// The register the constant was parked in must be dead, because the fold
/// removes the move that wrote it.
fn fold_immediate_arith(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    let parked = first.split_once(", ")?.1;
    let immediate = first
        .strip_prefix("movq ")?
        .strip_suffix(&format!(", {parked}"))?;
    if !fits_in_signed_32(immediate) {
        return None;
    }
    let digits = immediate.trim_start_matches('$');
    let second = lines.get(i + 1)?.trim_start();
    let third = lines.get(i + 2)?.trim_start();
    // The emitter writes the constant into %rax and copies it to the register
    // the operation reads, so the shape is four lines.
    if let Some(held) = second.strip_prefix("movq %rax, ") {
        if is_register(held) && held != "%rax" {
            if let Some((slot, loaded)) = split_movq(third) {
                if is_memory(slot) {
                    if let Some((left, right)) = split_arith(lines.get(i + 3)?.trim_start()) {
                        if left == held && right == loaded && has_immediate_form(lines[i + 3].trim_start()) {
                            if register_read_later(lines, i + 4, held) {
                                return None;
                            }
                            return Some((
                                vec![
                                    format!("    movq {slot}, {loaded}"),
                                    format!("    {} ${digits}, {loaded}", arith_op(lines[i + 3].trim_start())),
                                ],
                                4,
                            ));
                        }
                    }
                }
            }
        }
    }
    // The constant sits in the register the operation reads already.
    if let Some((left, right)) = split_arith(third) {
        if left == parked && has_immediate_form(third) {
            if let Some((slot, loaded)) = split_movq(second) {
                if is_memory(slot) && loaded == right {
                    if register_read_later(lines, i + 3, parked) {
                        return None;
                    }
                    return Some((
                        vec![
                            format!("    movq {slot}, {loaded}"),
                            format!("    {} ${digits}, {right}", arith_op(third)),
                        ],
                        3,
                    ));
                }
            }
        }
    }
    None
}

/// The opcode of an arithmetic line that takes an immediate.
fn arith_op(line: &str) -> &str {
    line.trim_start().split(' ').next().unwrap_or("")
}

/// The second load of a pair folds into the arithmetic, because an arithmetic
/// operation reads a memory operand in one instruction.
fn fold_memory_arith(lines: &[&str], i: usize) -> Option<Vec<String>> {
    let first = lines[i].trim_start();
    let (slot_one, held) = split_movq(first)?;
    if !is_memory(slot_one) {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let (slot_two, scratch) = split_movq(second)?;
    if !is_memory(slot_two) {
        return None;
    }
    let third = lines.get(i + 2)?.trim_start();
    let (left, right) = split_arith(third)?;
    if left != scratch || right != held {
        return None;
    }
    if !has_immediate_form(third) {
        return None;
    }
    if register_read_later(lines, i + 3, scratch) {
        return None;
    }
    Some(vec![
        format!("    movq {slot_one}, {held}"),
        format!("    {} {slot_two}, {held}", arith_op(third)),
    ])
}

fn split_arith(line: &str) -> Option<(&str, &str)> {
    let rest = line
        .strip_prefix("addq ")
        .or_else(|| line.strip_prefix("subq "))
        .or_else(|| line.strip_prefix("imulq "))
        .or_else(|| line.strip_prefix("andq "))
        .or_else(|| line.strip_prefix("orq "))
        .or_else(|| line.strip_prefix("xorq "))?;
    let (left, right) = rest.split_once(", ")?;
    Some((left, right))
}

fn has_immediate_form(line: &str) -> bool {
    matches!(arith_op(line), "addq" | "subq" | "imulq" | "andq" | "orq" | "xorq")
}

/// Whether any function in the program reads a binding of an enclosing frame.
///
/// A nested function is the only shape that does, and it is the only shape that
/// needs the saved `rbp` link, because reaching an outer frame walks the chain
/// of frame pointers. Everything else addresses its own words from `rsp`, which
/// needs no link and no instruction to establish one.
fn program_needs_frame_chain(program: &Program) -> bool {
    fn stmts_have_nested(stmts: &[Stmt]) -> bool {
        stmts.iter().any(|stmt| match stmt {
            Stmt::FnDecl { .. } => true,
            Stmt::Let { init, .. } => expr_has_nested(init),
            Stmt::Return { value, .. } => value.as_ref().is_some_and(expr_has_nested),
            Stmt::Expr(expr) => expr_has_nested(expr),
            Stmt::Assert { cond, message, .. } => {
                expr_has_nested(cond) || expr_has_nested(message)
            }
            Stmt::LetSome { init, otherwise, .. } => {
                expr_has_nested(init) || stmts_have_nested(otherwise)
            }
            Stmt::For { from, to, body, .. } => {
                expr_has_nested(from) || expr_has_nested(to) || expr_has_nested(body)
            }
            Stmt::While { cond, body, .. } => {
                expr_has_nested(cond) || expr_has_nested(body)
            }
            Stmt::Use { .. } | Stmt::TypeAlias { .. } => false,
        })
    }
    fn expr_has_nested(expr: &Expr) -> bool {
        match expr {
            Expr::Block { stmts, .. } => stmts_have_nested(stmts),
            Expr::Call { args, .. } => args.iter().any(expr_has_nested),
            Expr::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                expr_has_nested(cond)
                    || expr_has_nested(then_branch)
                    || else_branch.as_ref().is_some_and(|e| expr_has_nested(e))
            }
            Expr::Match { subject, arms, .. } => {
                expr_has_nested(subject)
                    || arms.iter().any(|arm| expr_has_nested(&arm.body))
            }
            Expr::Binary { lhs, rhs, .. } => expr_has_nested(lhs) || expr_has_nested(rhs),
            Expr::Unary { operand, .. } => expr_has_nested(operand),
            Expr::FieldAccess { object, .. } => expr_has_nested(object),
            Expr::Index { object, index, .. } => {
                expr_has_nested(object) || expr_has_nested(index)
            }
            Expr::Some { value, .. } => expr_has_nested(value),
            _ => false,
        }
    }
    program.stmts.iter().any(|stmt| match stmt {
        Stmt::FnDecl { body, .. } => expr_has_nested(body),
        Stmt::Let { init, .. } => expr_has_nested(init),
        Stmt::Expr(expr) => expr_has_nested(expr),
        _ => false,
    })
}

/// A comparison already sets the flags the branch reads, so materialising the
/// boolean into a byte and testing the byte is two instructions that carry no
/// work.
///
/// The emitter writes `cmpq`, then `setcc %al` to put the answer in a byte, then
/// `testb %al, %al` to move it into the flags, then a conditional jump. The
/// compare set the same flags to begin with, and `setcc` writes no flags, so the
/// jump can read the compare's flags directly and the middle two instructions
/// go.
///
/// The jump that follows says which way to aim: `jz` runs when the byte is zero,
/// which is when the condition did not hold, so it takes the inverse of `setcc`.
fn fold_comparison_branch(lines: &[&str], i: usize) -> Option<(Vec<String>, usize)> {
    let first = lines[i].trim_start();
    if !first.starts_with("cmpq ") && !first.starts_with("testq ") {
        return None;
    }
    let second = lines.get(i + 1)?.trim_start();
    let condition = second.strip_prefix("set")?.strip_suffix(" %al")?;
    // The emitter writes the byte into a word and tests the word; a pass that
    // already folded the widening leaves the byte test behind.
    let held = match lines.get(i + 2)?.trim_start().strip_prefix("movzbq %al, ") {
        Some(register) => {
            if lines.get(i + 3)?.trim_start() != format!("testq {register}, {register}") {
                return None;
            }
            register
        }
        None => {
            if lines.get(i + 2)?.trim_start() != "testb %al, %al" {
                return None;
            }
            "%al"
        }
    };
    let _ = held;
    let fifth = lines.get(if lines.get(i + 2)?.trim_start().contains("movzbq") { i + 4 } else { i + 3 })?.trim_start();
    let (jump, target) = fifth.split_once(' ')?;
    let wanted = match jump {
        "jz" => inverse_condition(condition)?,
        "jnz" => condition.to_string(),
        _ => return None,
    };
    if byte_register_read_later(lines, i + take_before_jump(lines, i)) {
        return None;
    }
    let wide = lines.get(i + 2)?.trim_start().contains("movzbq");
    Some((vec![lines[i].to_string(), format!("    j{wanted} {target}")], if wide { 5 } else { 4 }))
}

/// The condition code that holds when `setcc` does not.
fn inverse_condition(condition: &str) -> Option<String> {
    let inverse = match condition {
        "l" => "ge",
        "le" => "g",
        "g" => "le",
        "ge" => "l",
        "e" => "ne",
        "ne" => "e",
        "a" => "be",
        "ae" => "b",
        "b" => "ae",
        "be" => "a",
        "s" => "ns",
        "ns" => "s",
        "p" => "np",
        "np" => "p",
        _ => return None,
    };
    Some(inverse.to_string())
}

/// The line the jump sits on, which is where the block the jump ends stops.
fn take_before_jump(lines: &[&str], i: usize) -> usize {
    if lines.get(i + 2).map(|l| l.trim_start().contains("movzbq")).unwrap_or(false) {
        i + 5
    } else {
        i + 4
    }
}

/// True when some later line reads the byte register the comparison wrote,
/// within the block the jump ends.
///
/// Only the byte register counts. The fold deletes the `setcc` that writes it,
/// and nothing else: a later read of the whole register is a read of a value
/// something else wrote, which the emitter never derives from the byte.
fn byte_register_read_later(lines: &[&str], from: usize) -> bool {
    for line in lines.iter().skip(from).take(12) {
        let line = line.trim_start();
        if line.ends_with(':') || line.starts_with("jmp ") {
            return false;
        }
        if reads_register(line, "%al") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use flint_syntax::parse_source;

    fn assembly(src: &str) -> Result<String, Vec<CodegenError>> {
        let program = parse_source(src).expect("the source parses");
        emit(&program)
    }

    #[test]
    fn the_same_source_emits_the_same_bytes_twice() {
        let src = "let x = 1 + 2 * 3;\nlet y = { a: x, b: true };\n";
        let first = assembly(src).expect("it emits");
        let second = assembly(src).expect("it emits again");
        assert_eq!(first, second);
    }

    #[test]
    fn an_int_lands_in_rax() {
        let text = assembly("let x = 7;\n").expect("it emits");
        assert!(text.contains("movq $7, %rax"), "{text}");
        assert!(text.contains("flint_main:"), "{text}");
        assert!(text.contains("xorl %eax, %eax"), "{text}");
    }

    #[test]
    fn an_int_program_reports_its_value_as_the_status() {
        let text = assembly("42;\n").expect("it emits");
        assert!(!text.contains("xorl %eax, %eax"), "{text}");
    }

    #[test]
    fn a_string_becomes_a_static_pair() {
        let text = assembly("fn flint_rt_put_str(s: string): unit {}\nflint_rt_put_str(\"hi\");\n")
            .expect("it emits");
        assert!(text.contains(".quad"), "{text}");
        assert!(text.contains("call flint_rt_put_str"), "{text}");
    }

    #[test]
    fn seven_parameters_are_a_codegen_error() {
        let src =
            "fn f(a: int, b: int, c: int, d: int, e: int, f: int, g: int): int { return 1; }\n";
        let errors = assembly(src).expect_err("seven parameters do not fit");
        assert_eq!(errors[0].code.name(), "E_CODEGEN_TOO_MANY_PARAMETERS");
    }

    #[test]
    fn equality_on_two_records_walks_a_descriptor() {
        // The record comparison is a call into the runtime with a descriptor in
        // read-only memory, and the descriptor names each field's offset and
        // its kind, which is the shape the runtime walks.
        let src = "type P = { x: int, y: int };\nlet a: P = { x: 1, y: 2 };\nlet b: P = { x: 3, y: 4 };\nlet c = a == b;\n";
        let text = assembly(src).expect("the record comparison lowers");
        assert!(text.contains("call flint_rt_record_eq"), "{text}");
        assert!(text.contains("leaq .Lrec_0(%rip), %rdx"), "{text}");
        // Two fields, each a word, three words to an entry.
        assert!(
            text.contains(".quad 2\n    .quad 0, 1, 0\n    .quad 8, 1, 0"),
            "{text}"
        );
    }

    #[test]
    fn equality_on_two_records_with_a_string_field_compares_bytes() {
        let src = "type Card = { name: string };\nlet a: Card = { name: \"Ana\" };\nlet b: Card = { name: \"Ana\" };\nlet c = a == b;\n";
        let text = assembly(src).expect("the record comparison lowers");
        assert!(text.contains("call flint_rt_record_eq"), "{text}");
        // The string field carries kind two, and the comparison itself is the
        // runtime call, not a pointer comparison.
        assert!(text.contains(".quad 0, 2, 0"), "{text}");
    }

    #[test]
    fn equality_on_two_strings_calls_the_byte_comparator() {
        let src = "let a = \"Ana\";\nlet b = \"Ana\";\nlet c = a == b;\n";
        let text = assembly(src).expect("the string comparison lowers");
        // The comparison is inlined: byte-by-byte loop with length check first.
        assert!(text.contains("cmpq %rcx, %rsi"), "{text}");
        assert!(text.contains("movzbq"), "{text}");
        assert!(!text.contains("call flint_rt_str_eq"), "{text}");
    }

    #[test]
    fn six_parameters_are_allowed() {
        // Six arguments fill the six argument registers. The callee calls only
        // an inlinable function, so it inlines too; the register path is still
        // exercised because the arguments must be parked in registers (or slots
        // when the call inlines).
        let src = "fn g(): int { return 1; }\nfn f(a: int, b: int, c: int, d: int, e: int, h: int): int { g(); return a; }\nlet x = f(1, 2, 3, 4, 5, 6);\n";
        let text = assembly(src).expect("six parameters fit");
        // f is inlined because its only call target g is inlinable.
        assert!(
            !text.lines().any(|line| line.trim() == "call f"),
            "{text}"
        );
        // The answer (a = first argument = 1) ends up in %rax.
        assert!(text.contains("movq $1, %rax"), "{text}");
    }

    #[test]
    fn a_function_may_call_one_declared_later() {
        let src = "fn a(): int { return b(); }\nfn b(): int { return 3; }\nlet x = a();\n";
        assert!(assembly(src).is_ok());
    }

    #[test]
    fn a_nested_function_reads_a_let_of_the_function_that_holds_it() {
        let src = "fn outer(): int { let x = 5; fn inner(): int { return x; } return inner(); }\nlet y = outer();\n";
        assert!(assembly(src).is_ok(), "{:?}", assembly(src).err());
    }

    #[test]
    fn an_empty_body_names_a_bridge_or_errors() {
        let ok = "fn flint_rt_put_i64(v: int): unit {}\nflint_rt_put_i64(1);\n";
        assert!(assembly(ok).is_ok());
        let bad = "fn nothing(v: int): unit {}\nnothing(1);\n";
        let errors = assembly(bad).expect_err("no such bridge");
        assert_eq!(errors[0].code.name(), "E_CODEGEN_UNKNOWN_BRIDGE");
    }

    #[test]
    fn an_unknown_type_name_is_a_codegen_error() {
        let src = "let x: Nope = 1;\n";
        let errors = assembly(src).expect_err("no such type");
        assert_eq!(errors[0].code.name(), "E_CODEGEN_UNKNOWN_TYPE_NAME");
    }

    #[test]
    fn a_field_type_that_names_no_alias_is_a_codegen_error() {
        let src = "type Bad = { v: Nope };\nlet x: Bad = { v: 1 };\n";
        let errors = assembly(src).expect_err("no such alias");
        assert_eq!(errors[0].code.name(), "E_CODEGEN_RECORD_ALIAS_UNRESOLVED");
    }

    #[test]
    fn a_parameter_sits_below_the_scratch_words_of_its_function() {
        // `label` holds one parameter, and its body parks one word while it
        // evaluates a call. The frame therefore reserves two words, the
        // parameter's below the scratch word's, and this program declares no
        // nested function so the words are addressed from `rsp` with no frame
        // link. Neither word's store survives here: the parameter is consumed
        // from the register it arrived in, and the scratch load folds into the
        // register the call reads.
        let text = assembly("fn flint_rt_put_str(s: string): unit {}\nfn label(s: string): unit { flint_rt_put_str(s); }\nlabel(\"x\");\n")
            .expect("it emits");
        let body = text
            .split("label:")
            .nth(1)
            .expect("the function is emitted")
            .to_string();
        assert!(body.contains("subq $24, %rsp"), "{body}");
        assert!(!body.contains("%rbp"), "{body}");
    }

    #[test]
    fn a_top_level_binding_is_read_through_a_global_slot() {
        // A top-level binding lives in a slot of its own. A frame chain cannot
        // reach it, because the caller of a function need not be the function
        // whose frame held the binding, so the read is one load.
        let src = "let base = 1;\nfn get(): int { return base; }\nfn flint_rt_put_i64(v: int): unit {}\nflint_rt_put_i64(get(1));\n";
        let text = assembly(src).expect("it emits");
        let get = text
            .split("get:")
            .nth(1)
            .expect("the function is emitted")
            .to_string();
        assert!(get.contains("movq flint_g_0(%rip), %rax"), "{get}");
        assert!(text.contains(".bss"), "{text}");
    }

    #[test]
    fn an_alias_declared_later_resolves() {
        let src =
            "fn f(p: Point): int { return p.x; }\ntype Point = { x: int };\nlet y = f({ x: 2 });\n";
        assert!(assembly(src).is_ok());
    }
}

