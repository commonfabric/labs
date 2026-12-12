//! Values and references crossing the verified execution boundary.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    fmt,
    rc::{Rc, Weak},
};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::TimedLabel;

use super::QueryCursor;

/// A row's stable identity and its owning relation.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RowKey {
    pub relation: RelationId,
    pub id: Id,
}

/// A reference whose authority and label come from the authenticated snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reference {
    Row(RowKey),
    Field {
        row: RowKey,
        field: FieldId,
        writable: bool,
    },
    Handle(Id),
    Pattern {
        use_id: SubPlanUseId,
        bindings: BTreeMap<InputId, Datum>,
    },
}

/// A value with its own label. Nested data retains labels on its components.
#[derive(Clone)]
pub struct Datum {
    pub value: Rc<Value>,
    pub label: TimedLabel,
    pub(super) query_cursor: Option<Rc<QueryCursor>>,
    height: usize,
    nested_aliases: bool,
    pub(super) alias: Option<Weak<RefCell<Datum>>>,
}

impl fmt::Debug for Datum {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Datum")
            .field("value", &self.value)
            .field("label", &self.label)
            .finish()
    }
}

impl PartialEq for Datum {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value && self.label == other.label
    }
}

impl Eq for Datum {}

// The allocation budget is the same on native and WASM.
const DATUM_ACCOUNTED_BYTES: usize = 64;
const OBJECT_ENTRY_ACCOUNTED_BYTES: usize = 128;
const VALUE_ACCOUNTED_BYTES: usize = 128;
const BTREE_NODE_ACCOUNTED_BYTES: usize = 11 * (DATUM_ACCOUNTED_BYTES + 8) + 128;
const _: () = assert!(DATUM_ACCOUNTED_BYTES >= core::mem::size_of::<Datum>());
const _: () = assert!(8 >= core::mem::size_of::<FieldId>());
const _: () = assert!(8 >= core::mem::size_of::<InputId>());
const _: () = assert!(OBJECT_ENTRY_ACCOUNTED_BYTES >= core::mem::size_of::<(Text, Datum)>());
const _: () = assert!(
    VALUE_ACCOUNTED_BYTES >= core::mem::size_of::<Value>() + 2 * core::mem::size_of::<usize>()
);

impl Datum {
    /// Labels a scalar or the shape of a compound value.
    pub fn new(value: Value, label: TimedLabel) -> Self {
        let height = value
            .children()
            .map(|child| child.height.saturating_add(1))
            .max()
            .unwrap_or(0);
        let nested_aliases = value.children().any(Datum::has_aliases);
        Self {
            value: Rc::new(value),
            label,
            query_cursor: None,
            height,
            nested_aliases,
            alias: None,
        }
    }

    /// Returns the saved order position of a row returned by a window query.
    /// The host labels an opaque cursor token with this datum's label.
    pub fn query_cursor(&self) -> Option<&QueryCursor> {
        self.query_cursor.as_deref()
    }

    pub(super) fn replace_data(&mut self, other: &Self) {
        self.value = other.value.clone();
        self.height = other.height;
        self.nested_aliases = other.nested_aliases;
    }

    pub(super) fn has_aliases(&self) -> bool {
        self.alias.is_some() || self.nested_aliases
    }

    /// Visits the children in the value's deterministic structural order.
    pub(crate) fn children(&self) -> Box<dyn Iterator<Item = &Self> + '_> {
        self.value.children()
    }
}

impl Value {
    /// Estimates the allocation of this value's own data and shared child slots.
    pub(super) fn allocation_bytes(&self) -> usize {
        let payload = match self {
            Self::Text(text) | Self::Principal(text) => text.index_key().len(),
            Self::Bytes(bytes) | Self::Opaque(bytes) => bytes.0.len(),
            Self::Record(fields) => btree_allocation_bytes(fields.len()),
            Self::Object(fields) => fields.iter().fold(0_usize, |bytes, (name, _)| {
                bytes
                    .saturating_add(OBJECT_ENTRY_ACCOUNTED_BYTES)
                    .saturating_add(name.index_key().len())
            }),
            Self::Array(values) | Self::Set(values) => {
                values.len().saturating_mul(DATUM_ACCOUNTED_BYTES)
            }
            Self::Map(entries) => entries.len().saturating_mul(2 * DATUM_ACCOUNTED_BYTES),
            Self::Vector { components, .. } => components.len().saturating_mul(4),
            Self::Reference(Reference::Pattern { bindings, .. }) => {
                btree_allocation_bytes(bindings.len())
            }
            _ => 0,
        };
        payload.saturating_add(VALUE_ACCOUNTED_BYTES)
    }

    /// Visits the children in the value's deterministic structural order.
    pub(crate) fn children(&self) -> Box<dyn Iterator<Item = &Datum> + '_> {
        match self {
            Value::Record(fields) => Box::new(fields.values()),
            Value::Object(fields) => Box::new(fields.iter().map(|(_, value)| value)),
            Value::Array(values) | Value::Set(values) => Box::new(values.iter()),
            Value::Map(entries) => Box::new(entries.iter().flat_map(|(k, v)| [k, v])),
            Value::Union { payload, .. } | Value::Some(payload) => {
                Box::new(std::iter::once(payload))
            }
            Value::Reference(Reference::Pattern { bindings, .. }) => Box::new(bindings.values()),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// Bounds the height of newly assembled trees before they can be nested again.
    pub(super) fn exceeds_depth(&self) -> bool {
        self.children()
            .any(|child| child.height >= commonfabric_core_oplib::collections::MAX_DEPTH)
    }
}

/// Bounds a cloned B-tree with 11 slots per node and at least five occupied
/// slots per non-root node. The root can retain a node even when empty. The
/// per-node charge includes the child pointers, metadata, and alignment.
pub(super) fn btree_allocation_bytes(entries: usize) -> usize {
    (1 + entries.saturating_sub(1) / 5).saturating_mul(BTREE_NODE_ACCOUNTED_BYTES)
}

/// Portable function values. An optional carries its shape separately from its payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Undefined,
    Null,
    Some(Datum),
    Bool(bool),
    Int(i64),
    Number(Number),
    Decimal {
        coefficient: i64,
        scale: u32,
    },
    Text(Text),
    Trusted(PolicyId, Text),
    Bytes(Bytes),
    Principal(Text),
    Time(i64),
    Date(i64),
    Opaque(Bytes),
    Enum(u32),
    Record(BTreeMap<u32, Datum>),
    Object(Vec<(Text, Datum)>),
    Union {
        tag: u32,
        payload: Datum,
    },
    Array(Vec<Datum>),
    Map(Vec<(Datum, Datum)>),
    Set(Vec<Datum>),
    Reference(Reference),
    Vector {
        origin: VectorOrigin,
        components: Vec<Component>,
    },
    Reason(UnavailableReason),
}

impl Value {
    /// Compares scalar keys using same-value-zero, including undefined.
    pub(crate) fn same_key(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                let (a, b) = (f64::from_bits(a.bits()), f64::from_bits(b.bits()));
                commonfabric_core_oplib::collections::number_equal(a, b, true)
            }
            _ => self == other,
        }
    }

    /// Decodes a verified plan constant and labels its complete shape.
    pub(crate) fn literal(value: &Literal, label: &TimedLabel) -> Self {
        let child = |value: &Literal| Datum::new(Self::literal(value, label), label.clone());
        match value {
            Literal::Unit | Literal::None => Self::Undefined,
            Literal::Bool { value } => Self::Bool(*value),
            Literal::Number { value } => Self::Number(*value),
            Literal::Int { value } => Self::Int(*value),
            Literal::Decimal { coefficient, scale } => Self::Decimal {
                coefficient: *coefficient,
                scale: *scale,
            },
            Literal::String { value } => Self::Text(value.clone()),
            Literal::Bytes { value } => Self::Bytes(value.clone()),
            Literal::Time { ticks } => Self::Time(*ticks),
            Literal::Date { days } => Self::Date(*days),
            Literal::Opaque { value } => Self::Opaque(value.clone()),
            Literal::Enum { tag } => Self::Enum(*tag),
            Literal::Record { fields } => {
                Self::Record(fields.iter().map(|f| (f.field, child(&f.value))).collect())
            }
            Literal::Array { elements } => Self::Array(elements.iter().map(child).collect()),
            Literal::Union { tag, payload } => Self::Union {
                tag: *tag,
                payload: child(payload),
            },
            Literal::Some { value } => Self::Some(child(value)),
            Literal::Vector { origin, components } => Self::Vector {
                origin: origin.clone(),
                components: components.clone(),
            },
        }
    }
}
