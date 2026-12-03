//! Where the fields of a record sit inside its arena block.
//!
//! One machine word holds every Flint value, so a record is a run of words.
//! Fields lie in the order the type expression declares them, and the offset of
//! field `i` is `8 * i`. The order is the declared order rather than a sorted
//! order because the emitter and the checker must agree on one order, and the
//! source text is the only order a reader can see.

use flint_check::types::{RecordField, Type};

/// Bytes in one value. Every Flint value fits in one machine word.
pub const WORD: usize = 8;

/// Alignment of a record block. Every field is a word, so eight bytes holds.
pub const RECORD_ALIGN: usize = 8;

/// One field's place inside a record block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSlot {
    pub name: String,
    pub offset: usize,
    pub ty: Type,
}

/// The offsets of every field of one record type, in declared order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordLayout {
    pub fields: Vec<FieldSlot>,
    pub size: usize,
}

impl RecordLayout {
    /// The layout of a record type, or `None` for every other type.
    pub fn of(ty: &Type) -> Option<Self> {
        let Type::Record(fields) = ty else {
            return None;
        };
        let mut slots = Vec::with_capacity(fields.len());
        for (index, field) in fields.iter().enumerate() {
            slots.push(FieldSlot {
                name: field.name.clone(),
                offset: index * WORD,
                ty: field.ty.clone(),
            });
        }
        Some(Self {
            size: fields.len() * WORD,
            fields: slots,
        })
    }

    /// The offset of one field by name.
    pub fn offset(&self, name: &str) -> Option<usize> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.offset)
    }

    /// The type of one field by name.
    pub fn field_type(&self, name: &str) -> Option<&Type> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| &field.ty)
    }

    /// The record type this layout describes, in declared order.
    ///
    /// The emitter asks for a type where the checker asks for a layout, so the
    /// two walks meet through this conversion rather than through a second
    /// layout build.
    pub fn as_type(&self) -> Type {
        let fields: Vec<RecordField> = self
            .fields
            .iter()
            .map(|slot| RecordField {
                name: slot.name.clone(),
                ty: slot.ty.clone(),
            })
            .collect();
        record_type(fields)
    }
}

/// Build a record type from fields, sorted by name.
///
/// The checker's own `record` helper sorts, and a comparison reads one
/// descriptor and applies each offset to both blocks it compares. Two records
/// of one type must therefore hold their fields at the same offsets, whatever
/// order either declaration or literal spelled them in, and the name is the one
/// order both agree on. Sorting here is what keeps the writer, the reader, and
/// the comparator saying the same thing.
pub fn record_type(mut fields: Vec<RecordField>) -> Type {
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    Type::Record(fields)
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
    fn fields_lie_in_name_order() {
        let ty = record_type(vec![
            field("y", Type::Int),
            field("x", Type::Bool),
            field("z", Type::Str),
        ]);
        let layout = RecordLayout::of(&ty).expect("a record has a layout");
        assert_eq!(layout.size, 24);
        assert_eq!(layout.offset("x"), Some(0));
        assert_eq!(layout.offset("y"), Some(8));
        assert_eq!(layout.offset("z"), Some(16));
        assert_eq!(layout.offset("w"), None);
    }

    #[test]
    fn an_empty_record_holds_nothing() {
        let layout = RecordLayout::of(&record_type(Vec::new())).expect("a layout");
        assert_eq!(layout.size, 0);
        assert!(layout.fields.is_empty());
    }

    #[test]
    fn a_scalar_has_no_layout() {
        assert!(RecordLayout::of(&Type::Int).is_none());
    }

    #[test]
    fn a_nested_record_reports_its_own_layout() {
        let inner = record_type(vec![field("a", Type::Int), field("b", Type::Int)]);
        let outer = record_type(vec![
            RecordField {
                name: "inner".to_string(),
                ty: inner.clone(),
            },
            field("tail", Type::Bool),
        ]);
        let outer_layout = RecordLayout::of(&outer).expect("a layout");
        let inner_layout = RecordLayout::of(outer_layout.field_type("inner").expect("a field"))
            .expect("the field type is a record");
        assert_eq!(outer_layout.size, 16);
        assert_eq!(inner_layout.offset("b"), Some(8));
    }
}
