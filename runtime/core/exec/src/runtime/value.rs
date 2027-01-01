//! Values and references crossing the verified execution boundary.

use std::{
    cell::{OnceCell, RefCell},
    fmt,
    rc::{Rc, Weak},
};

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{
    ExternalIngest, IntegrityAtom, KernelFault, LabelDictionary, TimedLabel,
};

use super::QueryCursor;

/// The evidence of how a file came into its space, bound to its digest. For a
/// picture that was added by its address it says so, and not from where.
/// RULING-PENDING(LABEL-105) The channel of an upload binds the server's
/// receipt identifier to this digest and space across same-space copies.
pub fn file_evidence(
    file: &commonfabric_core_store::schema::BlobRef,
) -> Option<commonfabric_core_kernel::IntegrityAtom> {
    fn hex(id: &[u8; 32]) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(64);
        for byte in id {
            write!(out, "{byte:02x}").expect("hex digit");
        }
        out
    }
    let upload = file.upload.as_ref()?;
    Some(IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
        channel: if upload.from_address {
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/170
            "picture-address".into()
        } else {
            format!("upload/{}", hex(&upload.id))
        },
        audience: hex(&file.space),
        received_at: upload.received_at.to_string(),
        value_digest: hex(&file.hash),
    }))
}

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
    /// A pending wire input. Admission binds it to a local handle before execution.
    ExternalInstance(Box<([u8; 32], Id)>),
    Pattern {
        use_id: SubPlanUseId,
        bindings: PlanTable<InputId, Datum>,
    },
}

/// The rows of a query that a function receives without an array value.
#[derive(Clone)]
pub(crate) enum ScanRows {
    /// Reads of an element or of a slice produce values.
    Keys(Rc<Vec<(RowKey, TimedLabel)>>),
    /// Only the length can be read.
    Count(usize),
}

/// Mutable storage shared by aliases. The index points into insertion order.
pub(super) struct LocalCollection {
    pub datum: Datum,
    pub index: Option<Box<CollectionIndex>>,
    pub capacity: usize,
    /// One deepest element explains the array's cached height, even after a pop.
    pub deepest: Option<Datum>,
    pub depth: OnceCell<Rc<Value>>,
    // A large relation stays as ordered keys with per-occurrence labels.
    // Only indexed access or a bounded slice produces a value.
    pub rows: Option<ScanRows>,
}

impl LocalCollection {
    pub fn new(datum: Datum) -> Self {
        let capacity = match &*datum.value {
            Value::Array(items) | Value::Set(items) => items.len(),
            Value::Map(items) => items.len(),
            Value::Reason(_) => 0,
            _ => unreachable!(),
        };
        let deepest = match &*datum.value {
            Value::Array(items) => items.iter().max_by_key(|item| item.height).cloned(),
            _ => None,
        };
        Self {
            datum,
            deepest,
            depth: OnceCell::new(),
            index: None,
            rows: None,
            capacity,
        }
    }

    pub fn append_child(&mut self, child: &Datum) {
        if child.height >= self.datum.height {
            self.deepest = Some(child.clone());
            self.depth.take();
            self.datum.height = child.height + 1;
        }
        self.datum.nested_aliases |= child.has_aliases();
        self.datum.reasons |= child.reasons;
    }
}

/// The height histogram lets a replacement lower the collection's depth.
#[derive(Clone, Default, PartialEq)]
pub(super) struct CollectionIndex {
    pub positions: PlanTable<ScalarKey, usize>,
    pub scanned: usize,
    heights: [u16; commonfabric_core_oplib::collections::MAX_DEPTH],
    aliases: usize,
    reasons: usize,
}

impl CollectionIndex {
    pub fn add(&mut self, value: &Datum) {
        self.heights[value.height] += 1;
        self.aliases += usize::from(value.has_aliases());
        self.reasons += usize::from(value.reasons);
    }

    pub fn remove(&mut self, value: &Datum) {
        self.heights[value.height] -= 1;
        self.aliases -= usize::from(value.has_aliases());
        self.reasons -= usize::from(value.reasons);
    }

    pub fn apply(&self, datum: &mut Datum) {
        datum.height = self
            .heights
            .iter()
            .rposition(|n| *n > 0)
            .map_or(0, |i| i + 1);
        datum.nested_aliases = self.aliases != 0;
        datum.reasons = self.reasons != 0;
    }
}

/// SameValueZero keys. Each verified collection has one declared key type.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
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
#[cfg_attr(target_arch = "wasm32", repr(C))]
pub struct Datum {
    // Put the discriminant niche first on Wasm so Option and Result
    // can copy the remaining fields together.
    nested_aliases: bool,
    /// Whether this value, or one that it holds, can be an unavailable reason.
    reasons: bool,
    /// Not meaningful in a part of a container that has an `alias`: the
    /// collection behind the alias has the data (`held`).
    pub value: Rc<Value>,
    pub(super) query_cursor: Option<Rc<QueryCursor>>,
    height: usize,
    pub label: TimedLabel,
    pub(super) alias: Option<Weak<RefCell<LocalCollection>>>,
}

/// What a value keeps about everything that it holds.
struct Shape {
    height: usize,
    aliases: bool,
    reasons: bool,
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
        let Shape {
            height,
            aliases,
            reasons,
        } = value.shape();
        Self {
            value: Rc::new(value),
            label,
            query_cursor: None,
            height,
            nested_aliases: aliases,
            reasons,
            alias: None,
        }
    }

    /// The same value with another label.
    pub(super) fn with_label(&self, label: TimedLabel) -> Self {
        Self {
            value: self.value.clone(),
            label,
            query_cursor: self.query_cursor.clone(),
            height: self.height,
            nested_aliases: self.nested_aliases,
            reasons: self.reasons,
            alias: self.alias.clone(),
        }
    }

    /// Labels a value that has no parts, and that other data can share.
    pub(super) fn leaf(value: Rc<Value>, label: TimedLabel) -> Self {
        debug_assert!(value.children().next().is_none());
        Self {
            reasons: matches!(*value, Value::Reason(_)),
            value,
            label,
            query_cursor: None,
            height: 0,
            nested_aliases: false,
            alias: None,
        }
    }

    /// Record a projected occurrence without retaining provider sort fields.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn set_occurrence(&mut self, id: commonfabric_core_ir::identity::Id, position: u64) {
        self.query_cursor = Some(Rc::new(QueryCursor {
            id,
            input_order: Rc::new(super::QueryOrder::Ordinal(position)),
            fields: Default::default(),
        }));
    }

    /// Returns the saved order position of a row returned by a window query.
    /// The host labels an opaque cursor token with this datum's label.
    pub fn query_cursor(&self) -> Option<&QueryCursor> {
        self.query_cursor.as_deref()
    }

    /// Takes the data of another value and keeps the label.
    pub(crate) fn replace_data(&mut self, other: &Self) {
        self.value = other.value.clone();
        self.height = other.height;
        self.nested_aliases = other.nested_aliases;
        self.reasons = other.reasons;
    }

    pub(super) fn fits_child(&self) -> bool {
        self.height < commonfabric_core_oplib::collections::MAX_DEPTH
    }

    pub(super) fn refresh_shape(&mut self) {
        let shape = self.value.shape();
        self.height = shape.height;
        self.nested_aliases = shape.aliases;
        self.reasons = shape.reasons;
    }

    /// Compares what equality leaves out, except for the collections that the
    /// two values are aliases of.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn same_shape(&self, other: &Self) -> bool {
        self.height == other.height
            && self.nested_aliases == other.nested_aliases
            && self.reasons == other.reasons
            && self.query_cursor == other.query_cursor
    }

    pub(super) fn has_aliases(&self) -> bool {
        self.alias.is_some() || self.nested_aliases
    }

    /// Whether this value, or one that it holds, can be an unavailable reason. If
    /// not, no walk through the value is needed to tell.
    pub(crate) fn may_hold_reason(&self) -> bool {
        self.reasons
    }

    /// The instance that this reference names, if it is one and is present.
    pub fn instance(&self) -> Option<Id> {
        match &*self.value {
            Value::Reference(Reference::Handle(id)) => Some(*id),
            Value::Some(value) => value.instance(),
            _ => None,
        }
    }

    /// Every instance that this value names, at any depth.
    pub fn instances(&self) -> Vec<Id> {
        let mut found = vec![];
        let mut parts = vec![self];
        while let Some(part) = parts.pop() {
            match &*part.value {
                Value::Reference(Reference::Handle(id)) => found.push(*id),
                _ => parts.extend(part.children()),
            }
        }
        found
    }

    /// Visits the children in the value's deterministic structural order.
    pub fn children(&self) -> impl Iterator<Item = &Self> {
        self.value.children()
    }

    /// Joins the labels of this value and of every value that it holds.
    pub fn joined_label(&self, labels: &mut LabelDictionary) -> Result<TimedLabel, KernelFault> {
        join_nested_labels(self.label.clone(), self.children(), labels)
    }

    /// Whether this value is a failed computation, which a view goes on
    /// without (VIEW-79). No other reason is a failure.
    pub(crate) fn failed(&self) -> bool {
        matches!(*self.value, Value::Reason(UnavailableReason::Error))
    }

    /// Whether this value or one that it holds is a failed computation.
    pub(crate) fn has_failure(&self) -> bool {
        self.failed() || self.children().any(Self::has_failure)
    }

    /// Gives the first-ranked reason that this value, or one that it holds, is
    /// unavailable (VIEW-80).
    pub fn reason(&self) -> Option<UnavailableReason> {
        match *self.value {
            Value::Reason(reason) => Some(reason),
            _ => self
                .children()
                .filter_map(Self::reason)
                .min_by_key(|&reason| crate::availability::Reason::from(reason).priority()),
        }
    }
}

impl Value {
    /// Reports whether this value holds a file kept by a space other than
    /// `space`, at any depth.
    pub(super) fn holds_foreign_file(&self, space: &[u8; 32]) -> bool {
        matches!(self, Self::Blob(file) if file.space != *space)
            || self
                .children()
                .any(|child| child.value.holds_foreign_file(space))
    }

    /// Collects shape properties in one traversal of the immediate children.
    fn shape(&self) -> Shape {
        let mut shape = Shape {
            height: 0,
            aliases: false,
            reasons: matches!(self, Self::Reason(_)),
        };
        for child in self.children() {
            shape.height = shape.height.max(child.height.saturating_add(1));
            shape.aliases |= child.has_aliases();
            shape.reasons |= child.reasons;
        }
        shape
    }

    /// Estimates the allocation of this value's own data and shared child slots.
    pub(crate) fn allocation_bytes(&self) -> usize {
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
            Self::Blob(file) => 80 + file.media_type.len(),
            Self::Upload(input) => 104 + input.0.media_type.len() + input.1.len(),
            Self::Vector { components, .. } => components.len().saturating_mul(4),
            Self::Reference(Reference::Pattern { bindings, .. }) => {
                btree_allocation_bytes(bindings.len())
            }
            _ => 0,
        };
        payload.saturating_add(VALUE_ACCOUNTED_BYTES)
    }

    commonfabric_core_oplib::select_build! {
        browser {
            /// Traverses flat tables and vectors without boxing a separate
            /// iterator for every container shape.
            pub(crate) fn children(&self) -> impl Iterator<Item = &Datum> {
                (0..).map_while(|index| self.child(index))
            }

            #[inline(never)]
            fn child(&self, index: usize) -> Option<&Datum> {
                match self {
                    Value::Record(fields) => fields.values().nth(index),
                    Value::Object(fields) => Some(&fields.get(index)?.1),
                    Value::Array(values) | Value::Set(values) => values.get(index),
                    Value::Map(entries) => {
                        let (key, value) = entries.get(index / 2)?;
                        Some(if index.is_multiple_of(2) { key } else { value })
                    }
                    Value::Union { payload, .. } | Value::Some(payload) => {
                        (index == 0).then_some(payload)
                    }
                    Value::Reference(Reference::Pattern { bindings, .. }) => {
                        bindings.values().nth(index)
                    }
                    _ => None,
                }
            }
        }
        full {
            /// Visits the children in the value's deterministic structural order.
            pub(crate) fn children(&self) -> Children<'_> {
                match self {
                    Value::Record(fields) => Children::Fields(fields.values()),
                    Value::Object(fields) => Children::Named(fields.iter()),
                    Value::Array(values) | Value::Set(values) => Children::Items(values.iter()),
                    Value::Map(entries) => Children::Entries(None, entries.iter()),
                    Value::Union { payload, .. } | Value::Some(payload) => {
                        Children::One(Some(payload))
                    }
                    Value::Reference(Reference::Pattern { bindings, .. }) => {
                        Children::Bindings(bindings.values())
                    }
                    _ => Children::One(None),
                }
            }
        }
    }
}

commonfabric_core_oplib::select_build! {
    browser {}
    full {
        /// The parts of one value. Most values have none, and finding that out
        /// allocates nothing.
        pub(crate) enum Children<'a> {
            One(Option<&'a Datum>),
            Items(std::slice::Iter<'a, Datum>),
            Fields(std::collections::btree_map::Values<'a, u32, Datum>),
            Named(std::slice::Iter<'a, (Text, Datum)>),
            /// A value whose key was the last part, and the entries after it.
            Entries(Option<&'a Datum>, std::slice::Iter<'a, (Datum, Datum)>),
            Bindings(std::collections::btree_map::Values<'a, InputId, Datum>),
        }

        impl<'a> Iterator for Children<'a> {
            type Item = &'a Datum;

            fn next(&mut self) -> Option<&'a Datum> {
                match self {
                    Self::One(part) => part.take(),
                    Self::Items(items) => items.next(),
                    Self::Fields(fields) => fields.next(),
                    Self::Named(fields) => fields.next().map(|(_, value)| value),
                    Self::Entries(value, entries) => value.take().or_else(|| {
                        let (key, next) = entries.next()?;
                        *value = Some(next);
                        Some(key)
                    }),
                    Self::Bindings(bindings) => bindings.next(),
                }
            }
        }
    }
}

/// Bounds a cloned B-tree with 11 slots per node and at least five occupied
/// slots per non-root node. The root can retain a node even when empty. The
/// per-node charge includes the child pointers, metadata, and alignment.
pub(super) fn btree_allocation_bytes(entries: usize) -> usize {
    (1 + entries.saturating_sub(1) / 5).saturating_mul(BTREE_NODE_ACCOUNTED_BYTES)
}

/// Joins to `label` the labels of `values` and of every value that they hold.
pub(crate) fn join_nested_labels<'a>(
    mut label: TimedLabel,
    values: impl IntoIterator<Item = &'a Datum>,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, KernelFault> {
    let mut pending = Vec::from_iter(values);
    // A list can hold one value many times. What that holds is read once.
    let mut shared = super::Seen::default();
    while let Some(value) = pending.pop() {
        label = labels.join_ids(&label, &value.label)?;
        if Rc::strong_count(&value.value) == 1 || shared.insert(Rc::as_ptr(&value.value)) {
            pending.extend(value.children());
        }
    }
    Ok(label)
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
    Blob(Box<commonfabric_core_store::schema::BlobRef>),
    /// An event input awaiting admission at the host boundary.
    Upload(Box<(commonfabric_core_store::schema::BlobRef, Vec<u8>)>),
    Bytes(Bytes),
    Principal(Text),
    Time(i64),
    Date(i64),
    Opaque(Bytes),
    Enum(u32),
    Record(PlanTable<u32, Datum>),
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

    /// Compares key contents with SameValueZero, and does not compare labels.
    /// A caller whose result depends on the comparison observes them itself.
    /// Ordinary datum equality still distinguishes labels and signed zeros.
    pub fn same_key(&self, other: &Self) -> bool {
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
            (Self::Blob(a), Self::Blob(b)) => {
                a.space == b.space
                    && a.hash == b.hash
                    && a.media_type == b.media_type
                    && a.size == b.size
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
            Literal::Record { fields } => Self::Record(crate::table(crate::map_vec(fields, |f| {
                (f.field, child(&f.value))
            }))),
            Literal::Array { elements } => Self::Array(crate::map_vec(elements, child)),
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
fn record_keys_compare_nested_values_independently_of_labels() {
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};

    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(5)]],
            ..Label::default()
        })
        .unwrap();
    let record = |field, n, label| {
        let number = Datum::new(Value::Number(Number::new(n)), label);
        let item = Datum::new(Value::Some(number), public.clone());
        Value::Record(PlanTable::from([(
            field,
            Datum::new(Value::Array(vec![item]), public.clone()),
        )]))
    };
    let zero = record(1, 0.0, public.clone());
    let labeled = record(1, 0.0, secret.clone());
    assert_ne!(zero, labeled);
    assert!(zero.same_key(&labeled));
    assert!(zero.same_key(&record(1, -0.0, public.clone())));
    assert!(record(1, f64::NAN, secret.clone()).same_key(&record(1, f64::NAN, public.clone())));
    assert!(!zero.same_key(&record(1, 1.0, secret.clone())));
    assert!(!zero.same_key(&record(2, 0.0, secret)));
    assert!(!zero.same_key(&Value::Record(PlanTable::new())));
    assert!(ScalarKey::new(&zero).is_none());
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
fn children_keep_map_pairs_and_visit_record_and_binding_keys_in_order() {
    let label = commonfabric_core_kernel::LabelDictionary::new().public();
    let datum = |n| Datum::new(Value::Int(n), label.clone());
    let pairs = Value::Map(vec![(datum(3), datum(1)), (datum(2), datum(4))]);
    assert!(
        pairs
            .children()
            .eq([&datum(3), &datum(1), &datum(2), &datum(4)])
    );
    let record = Value::Record(PlanTable::from([(2, datum(2)), (1, datum(1))]));
    assert!(record.children().eq([&datum(1), &datum(2)]));
    let reference = Value::Reference(Reference::Pattern {
        use_id: SubPlanUseId(0),
        bindings: PlanTable::from([(InputId(2), datum(2)), (InputId(1), datum(1))]),
    });
    assert!(reference.children().eq([&datum(1), &datum(2)]));
}

#[test]
fn direct_input_is_neither_authorship_nor_ingest_evidence() {
    use commonfabric_core_kernel::{
        IntegrityMatchEnv, IntegrityPattern, integrity_satisfies_floor, join_integrity,
    };
    let marker = [super::direct_event("did:alice".into())];
    assert!(join_integrity(&marker, &marker).is_empty());
    for floor in [
        IntegrityPattern::AuthoredBy {
            sender: Some("did:alice".into()),
            message_id: None,
        },
        IntegrityPattern::ExternalIngest {
            channel: None,
            audience: None,
            kind: None,
            pinned_source: None,
            received_at: None,
            value_digest: None,
        },
    ] {
        assert!(!integrity_satisfies_floor(
            &marker,
            &[floor],
            &IntegrityMatchEnv {
                value_digest: Some(""),
                ..Default::default()
            }
        ));
    }
}

#[test]
fn same_key_compares_ordered_collections_and_tagged_payloads_without_labels() {
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};

    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let secret = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(5)]],
            ..Label::default()
        })
        .unwrap();
    let nested = |tag, n: f32, label: &TimedLabel| {
        let datum = |value| Datum::new(value, label.clone());
        let number = datum(Value::Number(Number::new(n.into())));
        let vector = datum(Value::Vector {
            origin: VectorOrigin::Numbers,
            components: vec![Component::new(n).unwrap()],
        });
        let items = datum(Value::Set(vec![number.clone(), vector]));
        Value::Union {
            tag,
            payload: datum(Value::Map(vec![(number, items)])),
        }
    };
    let zero = nested(1, 0., &public);
    assert!(zero.same_key(&nested(1, -0., &secret)));
    assert!(!zero.same_key(&nested(1, 1., &public)));
    assert!(!zero.same_key(&nested(2, 0., &public)));
    let tagged = |tag| Value::Union {
        tag,
        payload: Datum::new(Value::Int(1), public.clone()),
    };
    assert!(!tagged(1).same_key(&tagged(2)));
    assert!(ScalarKey::new(&tagged(1)) != ScalarKey::new(&tagged(2)));

    let item = |i| Datum::new(Value::Int(i), public.clone());
    let set = |a, b| Value::Set(vec![item(a), item(b)]);
    let map = |a, b| Value::Map(vec![(item(a), item(a)), (item(b), item(b))]);
    assert!(!set(1, 2).same_key(&set(2, 1)));
    assert!(!map(1, 2).same_key(&map(2, 1)));
    assert!(!map(1, 2).same_key(&Value::Map(vec![])));
    assert!(!map(1, 2).same_key(&Value::Map(vec![(item(1), item(1)), (item(2), item(3))])));
    let vector = |n| Value::Vector {
        origin: VectorOrigin::Numbers,
        components: vec![Component::new(n).unwrap()],
    };
    assert!(!vector(0.).same_key(&vector(1.)));
}

#[test]
fn the_evidence_of_a_picture_from_an_address_does_not_name_the_upload() {
    use commonfabric_core_store::schema::{BlobRef, Upload};
    let channel = |from_address| {
        let file = BlobRef {
            space: [1; 32],
            hash: [2; 32],
            media_type: "image/png".into(),
            size: 5,
            upload: Some(Box::new(Upload {
                id: [3; 32],
                received_at: 7,
                from_address,
            })),
        };
        match file_evidence(&file) {
            Some(IntegrityAtom::ExternalIngest(ExternalIngest::Channel { channel, .. })) => channel,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(channel(false), format!("upload/{}", "03".repeat(32)));
    assert_eq!(channel(true), "picture-address");
}

#[test]
fn same_key_uses_blob_identity_without_upload_evidence() {
    use commonfabric_core_store::schema::{BlobRef, Upload};

    let file = BlobRef {
        space: [1; 32],
        hash: [2; 32],
        media_type: "text/plain".into(),
        size: 42,
        upload: Some(Box::new(Upload {
            id: [3; 32],
            received_at: 7,
            from_address: false,
        })),
    };
    let blob = |file| Value::Blob(Box::new(file));
    let stored = blob(file.clone());
    let projected = blob(BlobRef {
        upload: None,
        ..file.clone()
    });
    assert_ne!(stored, projected);
    assert!(stored.same_key(&projected));
    assert!(!stored.same_key(&blob(BlobRef {
        space: [4; 32],
        ..file.clone()
    })));
    assert!(!stored.same_key(&blob(BlobRef {
        hash: [4; 32],
        ..file.clone()
    })));
    assert!(!stored.same_key(&blob(BlobRef {
        size: 43,
        ..file.clone()
    })));
    assert!(!stored.same_key(&blob(BlobRef {
        media_type: "text/html".into(),
        ..file
    })));
}
