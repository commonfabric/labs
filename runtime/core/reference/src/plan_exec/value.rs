//! Values and references crossing the reference interpreter boundary.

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

/// Mutable storage shared by aliases. The index points into insertion order.
pub(super) struct LocalCollection {
    pub datum: Datum,
    pub index: Option<Box<CollectionIndex>>,
    pub capacity: usize,
}

impl LocalCollection {
    pub fn new(datum: Datum) -> Self {
        let capacity = match &*datum.value {
            Value::Array(items) | Value::Set(items) => items.len(),
            Value::Map(items) => items.len(),
            _ => unreachable!(),
        };
        Self {
            datum,
            index: None,
            capacity,
        }
    }
}

/// The height histogram lets a replacement lower the collection's depth.
#[derive(Default)]
pub(super) struct CollectionIndex {
    pub positions: BTreeMap<ScalarKey, usize>,
    pub scanned: usize,
    heights: [u16; commonfabric_core_oplib::collections::MAX_DEPTH],
    aliases: usize,
}

impl CollectionIndex {
    pub fn add(&mut self, value: &Datum) {
        self.heights[value.height] += 1;
        self.aliases += usize::from(value.has_aliases());
    }

    pub fn remove(&mut self, value: &Datum) {
        self.heights[value.height] -= 1;
        self.aliases -= usize::from(value.has_aliases());
    }

    pub fn apply(&self, datum: &mut Datum) {
        datum.height = self
            .heights
            .iter()
            .rposition(|n| *n > 0)
            .map_or(0, |i| i + 1);
        datum.nested_aliases = self.aliases != 0;
    }
}

/// SameValueZero keys. Each verified collection has one declared key type.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum ScalarKey {
    Undefined,
    Null,
    Bool(bool),
    Int(i64),
    Number(u64),
    Decimal(i64, u32),
    Text(Text),
    Principal(Text),
    Time(i64),
    Date(i64),
    Enum(u32),
    Union(u32, Box<Self>),
    Bytes(Bytes),
    Opaque(Bytes),
    Row(RowKey),
    Handle(Id),
    Field(RowKey, FieldId, bool),
}

impl ScalarKey {
    pub fn new(value: &Value) -> Option<Self> {
        Some(match value.key_payload() {
            Value::Undefined => Self::Undefined,
            Value::Null => Self::Null,
            Value::Bool(v) => Self::Bool(*v),
            Value::Int(v) => Self::Int(*v),
            Value::Number(v) => Self::Number(if f64::from_bits(v.bits()) == 0.0 {
                0
            } else {
                v.bits()
            }),
            Value::Decimal { coefficient, scale } => Self::Decimal(*coefficient, *scale),
            Value::Text(v) => Self::Text(v.clone()),
            Value::Principal(v) => Self::Principal(v.clone()),
            Value::Time(v) => Self::Time(*v),
            Value::Date(v) => Self::Date(*v),
            Value::Enum(v) => Self::Enum(*v),
            Value::Union { tag, payload } => {
                Self::Union(*tag, Box::new(Self::new(&payload.value)?))
            }
            Value::Bytes(v) => Self::Bytes(v.clone()),
            Value::Opaque(v) => Self::Opaque(v.clone()),
            Value::Reference(Reference::Row(v)) => Self::Row(v.clone()),
            Value::Reference(Reference::Handle(v)) => Self::Handle(*v),
            Value::Reference(Reference::Field {
                row,
                field,
                writable,
            }) => Self::Field(row.clone(), *field, *writable),
            _ => return None,
        })
    }
}

/// A value with its own label. Nested data retains labels on its components.
#[derive(Clone)]
pub struct Datum {
    pub value: Rc<Value>,
    pub label: TimedLabel,
    pub(super) query_cursor: Option<Rc<QueryCursor>>,
    height: usize,
    nested_aliases: bool,
    pub(super) alias: Option<Weak<RefCell<LocalCollection>>>,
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
    /// The value whose label a requirement for integrity tests (LABEL-92). An
    /// expression that makes an optional value or a union gives it a label of its
    /// own. That label is about the choice, and not about the value inside.
    pub(super) fn tested(&self) -> &Self {
        let mut value = self;
        while let Value::Some(inner) | Value::Union { payload: inner, .. } = &*value.value {
            value = inner;
        }
        value
    }

    /// Gives the values inside an optional value or a union the label of the whole.
    /// The store has one label for a field, and returns it with each of them.
    pub(super) fn cover(&mut self) {
        let label = self.label.clone();
        let mut value = self;
        while matches!(*value.value, Value::Some(_) | Value::Union { .. }) {
            let (Value::Some(inner) | Value::Union { payload: inner, .. }) =
                Rc::make_mut(&mut value.value)
            else {
                return;
            };
            inner.label = label.clone();
            value = inner;
        }
    }

    /// Gives the form that a `Map` key or a `Set` element is kept in.
    pub(super) fn without_negative_zero(mut self) -> Self {
        fn found(value: &Value) -> bool {
            match value {
                Value::Number(n) => n.bits() == (-0.0_f64).to_bits(),
                Value::Some(inner) | Value::Union { payload: inner, .. } => found(&inner.value),
                _ => false,
            }
        }
        if !found(&self.value) {
            return self;
        }
        self.value = Rc::new(match &*self.value {
            Value::Some(inner) => Value::Some(inner.clone().without_negative_zero()),
            Value::Union { tag, payload } => Value::Union {
                tag: *tag,
                payload: payload.clone().without_negative_zero(),
            },
            _ => Value::Number(Number::new(0.0)),
        });
        self
    }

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

    pub(super) fn fits_child(&self) -> bool {
        self.height < commonfabric_core_oplib::collections::MAX_DEPTH
    }

    pub(super) fn refresh_shape(&mut self) {
        self.height = self
            .value
            .children()
            .map(|v| v.height + 1)
            .max()
            .unwrap_or(0);
        self.nested_aliases = self.value.children().any(Datum::has_aliases);
    }

    pub(super) fn append_child(&mut self, child: &Datum) {
        self.height = self.height.max(child.height + 1);
        self.nested_aliases |= child.has_aliases();
    }

    pub(super) fn has_aliases(&self) -> bool {
        self.alias.is_some() || self.nested_aliases
    }

    /// Visits the children in the value's deterministic structural order.
    pub(super) fn children(&self) -> Box<dyn Iterator<Item = &Self> + '_> {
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
    pub(super) fn children(&self) -> Box<dyn Iterator<Item = &Datum> + '_> {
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
    Blob(Box<([u8; 32], [u8; 32], Text, u64)>),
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
    /// Charges for the scalar payload and the tag of each enclosing union.
    pub(super) fn key_allocation_bytes(&self) -> usize {
        match self.key_payload() {
            Self::Union { payload, .. } => {
                VALUE_ACCOUNTED_BYTES.saturating_add(payload.value.key_allocation_bytes())
            }
            value => value.allocation_bytes(),
        }
    }

    /// Whether the value is `NaN`, also as a case of a union. It has a key, but
    /// `===` holds for no value beside it, not even for another `NaN`.
    pub(super) fn is_nan(&self) -> bool {
        match self.key_payload() {
            Self::Number(n) => f64::from_bits(n.bits()).is_nan(),
            Self::Union { payload, .. } => payload.value.is_nan(),
            _ => false,
        }
    }

    /// A present optional shares its key with its payload.
    pub(super) fn key_payload(&self) -> &Self {
        let mut value = self;
        while let Self::Some(inner) = value {
            value = &inner.value;
        }
        value
    }

    /// Compares key contents with SameValueZero. Callers observe labels separately.
    /// Ordinary datum equality still distinguishes labels and signed zeros.
    pub(crate) fn same_key(&self, other: &Self) -> bool {
        match (self.key_payload(), other.key_payload()) {
            (Self::Number(a), Self::Number(b)) => {
                let (a, b) = (f64::from_bits(a.bits()), f64::from_bits(b.bits()));
                commonfabric_core_oplib::collections::number_equal(a, b, true)
            }
            (Self::Record(a), Self::Record(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|((k, x), (l, y))| k == l && x.value.same_key(&y.value))
            }
            (Self::Object(a), Self::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|((k, x), (l, y))| k == l && x.value.same_key(&y.value))
            }
            (Self::Array(a), Self::Array(b)) | (Self::Set(a), Self::Set(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.value.same_key(&y.value))
            }
            (Self::Map(a), Self::Map(b)) => {
                a.len() == b.len()
                    && a.iter().zip(b).all(|((k, x), (l, y))| {
                        k.value.same_key(&l.value) && x.value.same_key(&y.value)
                    })
            }
            (Self::Union { tag: a, payload: x }, Self::Union { tag: b, payload: y }) => {
                a == b && x.value.same_key(&y.value)
            }
            (
                Self::Vector {
                    origin: a,
                    components: x,
                },
                Self::Vector {
                    origin: b,
                    components: y,
                },
            ) => {
                a == b
                    && x.len() == y.len()
                    && x.iter()
                        .zip(y)
                        .all(|(u, v)| f32::from_bits(u.bits()) == f32::from_bits(v.bits()))
            }
            (left, right) => left == right,
        }
    }

    /// Decodes a verified plan constant and labels its complete shape.
    pub(crate) fn literal(value: &Literal, label: &TimedLabel) -> Self {
        let child = |value: &Literal| Datum::new(Self::literal(value, label), label.clone());
        match value {
            Literal::Unit | Literal::None => Self::Undefined,
            Literal::Null => Self::Null,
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

    /// Returns plain data as a plan literal without its labels, or `None` for
    /// a value that plain data cannot hold.
    pub(crate) fn to_literal(&self) -> Option<Literal> {
        let child = |value: &Datum| value.value.to_literal();
        Some(match self {
            Self::Undefined => Literal::None,
            Self::Null => Literal::Null,
            Self::Opaque(value) => Literal::Opaque {
                value: value.clone(),
            },
            Self::Bool(value) => Literal::Bool { value: *value },
            Self::Number(value) => Literal::Number { value: *value },
            Self::Text(value) => Literal::String {
                value: value.clone(),
            },
            Self::Enum(tag) => Literal::Enum { tag: *tag },
            Self::Some(value) => Literal::Some {
                value: Box::new(child(value)?),
            },
            Self::Array(values) => Literal::Array {
                elements: values.iter().map(child).collect::<Option<_>>()?,
            },
            Self::Record(fields) => Literal::Record {
                fields: fields
                    .iter()
                    .filter(|(_, value)| *value.value != Self::Undefined)
                    .map(|(&field, value)| {
                        // An optional field can hold a wrapped value.
                        let value = match &*value.value {
                            Self::Some(value) => value,
                            _ => value,
                        };
                        Some(LiteralField {
                            field,
                            value: child(value)?,
                        })
                    })
                    .collect::<Option<_>>()?,
            },
            Self::Union { tag, payload } => Literal::Union {
                tag: *tag,
                payload: Box::new(child(payload)?),
            },
            _ => return None,
        })
    }
}

#[test]
fn union_scalar_keys_agree_in_scans_and_indexes() {
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};

    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let restricted = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(5)]],
            ..Label::default()
        })
        .unwrap();
    let union = |tag, value, label| Value::Union {
        tag,
        payload: Datum::new(value, label),
    };
    let number = |n, label| union(0, Value::Number(Number::new(n)), label);
    let zero = number(0.0, public.clone());
    let text = union(1, Value::Text("0".into()), restricted.clone());
    for (stored, probe) in [
        (number(-0.0, public.clone()), zero.clone()),
        (number(0.0, restricted.clone()), zero.clone()),
        (
            number(f64::NAN, restricted),
            number(f64::NAN, public.clone()),
        ),
        (
            text.clone(),
            union(1, Value::Text("0".into()), public.clone()),
        ),
        (Value::Some(Datum::new(zero.clone(), public)), zero.clone()),
    ] {
        assert!(stored.same_key(&probe));
        let key = ScalarKey::new(&stored).expect("scalar union key");
        assert!(Some(key) == ScalarKey::new(&probe));
    }
    assert!(!zero.same_key(&text));
    assert!(ScalarKey::new(&zero) != ScalarKey::new(&text));
}

#[test]
fn nested_keys_follow_scalar_equality() {
    let public = commonfabric_core_kernel::LabelDictionary::new().public();
    let key = |n| {
        let number = Datum::new(Value::Number(Number::new(n)), public.clone());
        let array = Datum::new(Value::Array(vec![number]), public.clone());
        let record = Datum::new(Value::Record([(1, array)].into()), public.clone());
        Value::Object(vec![("field".into(), record)])
    };
    assert!(key(-0.0).same_key(&key(0.0)));
    assert!(key(f64::NAN).same_key(&key(f64::NAN)));
    assert!(!key(0.0).same_key(&key(f64::NAN)));
}

#[test]
fn optional_scalar_keys_agree_in_scans_and_indexes() {
    let public = commonfabric_core_kernel::LabelDictionary::new().public();
    let some = |value| Value::Some(Datum::new(value, public.clone()));
    let bare = Value::Number(Number::new(0.0));
    let wrapped = some(Value::Number(Number::new(-0.0)));
    assert!(wrapped.same_key(&bare));
    assert!(bare.same_key(&wrapped));
    assert!(wrapped.same_key(&some(bare.clone())));
    assert!(!wrapped.same_key(&Value::Undefined));
    assert!(ScalarKey::new(&wrapped) == ScalarKey::new(&bare));
}

#[test]
fn null_and_absence_stay_apart_as_literals() {
    let public = commonfabric_core_kernel::LabelDictionary::new().public();
    let null = Value::literal(&Literal::Null, &public);
    assert!(matches!(null, Value::Null));
    assert!(matches!(null.to_literal(), Some(Literal::Null)));
    let absent = Value::literal(&Literal::None, &public);
    assert!(matches!(absent.to_literal(), Some(Literal::None)));
}
