//! Portable typed plans and their canonical executable identity.

use codec::{Reader, Wire, Writer};

pub use commonfabric_core_oplib::text::Text;

pub use crate::identity::SiteId;
pub use codec::{
    Bytes, CodecError, Component, DecodeError, FlowCheckLimits, MAX_HEADER_BYTES, Number,
    decode_executable, decode_executable_located, decode_flow_check, decode_flow_check_with_limits,
    decode_hashed_executable, decode_plan, encode_executable, encode_flow_check, encode_plan,
    executable_hash, executable_lineage, plan_hash, template_hash, transformation_binding,
};
#[cfg(feature = "measure")]
pub use codec::{DECODES, UNREADABLE};

// A field can specify a reader that applies a tighter limit to its wire type.
macro_rules! read_field {
    ($reader:ident, $ty:ty) => {
        <$ty>::read($reader)
    };
    ($reader:ident, $ty:ty, $read:ident) => {
        $reader.$read()
    };
}

// The declarations below are the wire schema. Field order and tags are part
// of the format so the data types and both directions of the codec stay in sync.
macro_rules! record {
    ($(#[$meta:meta])* $name:ident { $($field:ident: $ty:ty $(=> $read:ident)?),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Eq, PartialEq)]
        pub struct $name { $(pub $field: $ty),* }

        impl Wire for $name {
            fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
                writer.nested(|writer| {
                    $(self.$field.write(writer)?;)*
                    Ok(())
                })
            }

            fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
                reader.nested(|reader| Ok(Self { $($field: read_field!(reader, $ty $(, $read)?)?),* }))
            }
        }
    };
}

// A group of wire words can contain IDs from several namespaces. Convert
// each word to its declared type only after the shared arity check.
trait Operand<T> {
    fn operand(value: T) -> Self;
}

impl<T> Operand<T> for T {
    fn operand(value: T) -> Self {
        value
    }
}

// Word-sized discriminants let Wasm copy aligned payloads in one block.
// The wire tag stays one byte.
//
// Brackets group the leading operands that use the same reader. The
// number of names determines the arity, including zero for other tags.
macro_rules! tagged {
    ($(#[$meta:meta])* $name:ident {
        $($tag:literal => $variant:ident $({
            $([$($id:ident: $prefix:ty),+])?
            $($field:ident: $ty:ty $(=> $read:ident)?),* $(,)?
        })?),* $(,)?
    } $(operands($init:expr))? $(validate $validate:ident)?) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Eq, PartialEq)]
        #[cfg_attr(target_arch = "wasm32", repr(u32))]
        pub enum $name {
            $($variant $({ $($($id: $prefix,)+)? $($field: $ty),* })?),*
        }

        impl Wire for $name {
            fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
                writer.nested(|writer| {
                    match self {
                        $(Self::$variant $({ $($($id,)+)? $($field),* })? => {
                            writer.tag($tag)?;
                            $($($($id.write(writer)?;)+)? $($field.write(writer)?;)*)?
                        }),*
                    }
                    $(self.$validate()?;)?
                    Ok(())
                })
            }

            fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
                reader.nested(|reader| {
                    let tag = reader.tag()?;
                    let _arity: u8 = match tag {
                        $($($($tag => [$(stringify!($id)),+].len() as u8,)?)?)*
                        _ => 0,
                    };
                    $(let mut operands = $init;
                    reader.operands(&mut operands[..usize::from(_arity)])?;)?
                    let value = match tag {
                        $($tag => {
                            $($(let [$($id,)+ ..] = operands;)?)?
                            Self::$variant $({
                                $($($id: <$prefix as Operand<_>>::operand($id),)+)?
                                $($field: read_field!(reader, $ty $(, $read)?)?),*
                            })?
                        },)*
                        tag => return Err(reader.fail(CodecError::UnknownTag(codec::detail(tag)))),
                    };
                    $(value.$validate().map_err(|e| reader.fail(e))?;)?
                    Ok(value)
                })
            }
        }
    };
}

macro_rules! identifiers {
    ($ty:ty; $($(#[$meta:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(pub $ty);

        impl Operand<$ty> for $name {
            fn operand(value: $ty) -> Self { Self(value) }
        }

        impl Wire for $name {
            fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
                self.0.write(writer)
            }

            #[cfg_attr(target_arch = "wasm32", inline(always))]
            fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
                Ok(Self(<$ty>::read(reader)?))
            }
        }
    )+};
}

mod changes;
mod codec;
mod exchange;
mod function;
mod json;
mod map;
mod policy;
mod query;
#[cfg(not(target_arch = "wasm32"))]
mod search;
mod template;
mod writes;

pub use changes::{Changes, MAX_CALLS, MAX_CHANGE_STEPS};
pub use exchange::*;
pub use function::*;
pub use json::JsonError;
pub use map::{PlanKeys, PlanMap, PlanSet, PlanTable, first_duplicate, stable_sort_by};
pub use policy::*;
pub use query::*;
#[cfg(not(target_arch = "wasm32"))]
pub use search::{ComputedTextSearch, StoredTextSearch};
pub use template::*;
pub use writes::{MAX_WRITE_STEPS, Writes};

identifiers!(u32;
    TypeId, RelationId, FieldId, InputId, QueryId, ViewId, ConstantId, FunctionId,
    HandlerId, RuleId, EffectId, TemplateId, PolicyId, InterfaceId, VerbId,
    SubPlanUseId, SearchIndexId, ExportQueryId, ExportFieldId, ParameterId,
);

identifiers!([u8; 32];
    /// SHA-256 digest of the canonical executable frame.
    PlanHash, LineageId, ProfileHash,
);

/// The fields of a selection that a text editor sends, in the order in which a
/// record holds them.
pub const SELECTION: [&str; 4] = ["from", "hasUnconfirmedBefore", "to", "version"];

/// SHA-256 of the versioned profile name `commonfabric.compiled-row.bootstrap.v1`.
pub const BOOTSTRAP_EXECUTION_PROFILE: ProfileHash = ProfileHash([
    0xda, 0xf0, 0x7a, 0xfa, 0x2a, 0x35, 0x4e, 0x67, 0xbf, 0xcd, 0xc6, 0x48, 0x70, 0x3a, 0x7c, 0x00,
    0x0d, 0x24, 0xe0, 0xa5, 0xac, 0xef, 0x4d, 0xa9, 0x9a, 0x78, 0x3c, 0xc0, 0xab, 0x9e, 0x49, 0xef,
]);

impl ProfileHash {
    /// The verifier and the store upgrade check share the core's supported profiles.
    pub fn is_supported(self) -> bool {
        self == BOOTSTRAP_EXECUTION_PROFILE
    }
}

impl Wire for SiteId {
    fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
        self.0.write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
        Ok(Self(Wire::read(reader)?))
    }
}

/// A compiled plan and its optional diagnostic attachment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub executable: ExecutablePlan,
    pub debug: Option<DebugInfo>,
}

record! {
    /// All sections that determine plan identity, in wire order.
    ExecutablePlan {
        header: Header,
        types: Vec<TypeDef>,
        relations: PlanTable<RelationId, RelationDef>,
        inputs: PlanTable<InputId, InputDef>,
        queries: PlanTable<QueryId, QueryDef>,
        views: PlanTable<ViewId, ViewDef>,
        constants: Vec<Constant>,
        functions: Vec<Function>,
        handlers: PlanTable<HandlerId, HandlerDef>,
        rules: PlanTable<RuleId, RuleDef>,
        effects: PlanTable<EffectId, EffectDef>,
        templates: PlanTable<TemplateId, PlanTemplate>,
        sub_plans: PlanTable<SubPlanUseId, SubPlanUse>,
        policies: PlanTable<PolicyId, PolicyDef>,
        labels: PlanTable<LabelTarget, LabelExpr>,
        interface: InterfaceDef,
    }
}

record! {
    Header {
        format_version: u32,
        language_version: u32,
        execution_profile: ProfileHash,
        lineage: LineageId,
    }
}

tagged! {
    TypeDef {
        0 => Unit,
        1 => Bool,
        2 => Number,
        3 => Int,
        4 => Decimal { scale: u32 },
        5 => String,
        6 => Bytes,
        7 => Principal,
        8 => Time,
        9 => Date,
        10 => Opaque,
        11 => Enum { cases: PlanTable<u32, Text> },
        12 => Record { fields: PlanTable<u32, FieldType> },
        13 => Union { cases: PlanTable<u32, TypeId> },
        14 => Array { element: TypeId },
        15 => Optional { value: TypeId },
        16 => Row { fields: PlanTable<FieldId, FieldType> },
        17 => Reference { kind: RefKind },
        18 => Signature { parameters: Vec<TypeId>, result: TypeId },
        19 => Map { key: TypeId, value: TypeId },
        20 => Set { element: TypeId },
        21 => Available { value: TypeId },
        22 => UnavailableReason,
        23 => Vector { source: VectorSource },
        // Tag 24 is reserved.
        25 => Null,
        26 => Blob,
    }
}

tagged! {
    RefKind {
        0 => RowRef { [row_type: TypeId] },
        1 => FieldRef { [row_type: TypeId, field: FieldId] },
        2 => Writable { [row_type: TypeId, field: FieldId] },
        3 => Collection { [row_type: TypeId] },
        4 => Output { [row_type: TypeId] },
        5 => Query { [signature: TypeId] },
        6 => Members { [interface: InterfaceId] },
        7 => PerRowRef { [interface: InterfaceId, owner: TypeId] },
        8 => PatternRef { [interface: InterfaceId] },
        9 => Verb { [signature: TypeId] },
        10 => Instance { [interface: InterfaceId] },
    } operands([0u32; 2])
}

tagged! {
    VectorSource {
        0 => Numbers,
        1 => Effect { sink: EffectId },
        // Derived requests declare a repeatable sink. The installation binds its model.
        2 => Embedding { sink: String, repeatable: bool },
    }
}

tagged! {
    #[derive(Copy)]
    UnavailableReason {
        0 => Pending,
        1 => Syncing,
        2 => Refused,
        3 => Error,
        4 => Obsolete,
    }
}

record! {
    FieldType {
        ty: TypeId,
        optional: bool,
        requires_integrity: Option<PolicyId>,
    }
}

impl FieldType {
    /// This type with `undefined` in its flag only. A stored field whose own
    /// type is optional is optional too (LANG-96). Both forms store the same
    /// values.
    pub fn held(&self, types: &[TypeDef]) -> Self {
        match types.get(self.ty.0 as usize) {
            Some(&TypeDef::Optional { value }) => Self {
                ty: value,
                optional: true,
                ..*self
            },
            _ => self.clone(),
        }
    }
}

tagged! {
    #[derive(Copy)]
    Scope {
        0 => PerSpace,
        1 => PerUser,
        2 => PerSession,
    }
}

tagged! {
    RowKind {
        0 => Record,
        1 => Statement { subject: FieldId },
    }
}

tagged! {
    StorageClass {
        0 => Packed,
        1 => Column,
        2 => CollaborativeText,
        3 => Presence,
    }
}

record! {
    /// A stable field slot. The store assigns positions within each layout.
    FieldDef {
        ty: FieldType,
        nested_path: Option<NestedPath>,
        storage: StorageClass,
        default: Option<ConstantId>,
        floor: Option<PolicyId>,
        write_ceiling: Option<PolicyId>,
    }
}

impl FieldDef {
    /// Selects the write policy whose integrity requirement accompanies the ceiling.
    pub fn write_policy(&self, policies: &RelationPolicies) -> Option<PolicyId> {
        self.write_ceiling
            .or(policies.write_ceiling)
            .or(self.floor)
            .or(policies.declared_floor)
    }

    /// An explicit field requirement takes precedence over the write policy.
    pub fn write_requirement(&self, policies: &RelationPolicies) -> Option<PolicyId> {
        self.ty
            .requires_integrity
            .or_else(|| self.write_policy(policies))
    }
}

record! {
    NestedPath {
        root: FieldId,
        members: Vec<NestedMember>,
    }
}

tagged! {
    NestedMember {
        0 => RecordField { slot: u32 },
        1 => UnionCase { tag: u32 },
    }
}

record! {
    RelationDef {
        row_type: TypeId,
        kind: RowKind,
        scope: Scope,
        fields: PlanTable<FieldId, FieldDef>,
        owner_column: Option<FieldId>,
        policies: RelationPolicies,
        allow_skip: bool,
        indexes: PlanTable<SearchIndexId, IndexDef>,
        source: RelationSource,
    }
}

impl RelationDef {
    /// Scope suffix used by the schema lock and singleton input bindings.
    pub fn scope_name(&self) -> &'static str {
        match self.scope {
            Scope::PerSpace => "PerSpace",
            Scope::PerUser => "PerUser",
            Scope::PerSession if self.presence() => "Presence",
            Scope::PerSession => "PerSession",
        }
    }

    /// Physical session partitions carry ephemeral fields in the client only.
    pub fn presence(&self) -> bool {
        self.scope == Scope::PerSession
            && !self.fields.is_empty()
            && self
                .fields
                .values()
                .all(|f| f.storage == StorageClass::Presence)
    }

    /// A local event has no server to establish authority or attest writes,
    /// while pure confidentiality floors are enforced locally against the
    /// server-delivered browser policy.
    pub fn session_local(&self, policies: &PlanTable<PolicyId, PolicyDef>) -> bool {
        self.session_local_with(|id| policies.get(&id).is_some_and(PolicyDef::session_local))
    }

    /// Applies `session_local` with the caller's answer for each policy.
    pub fn session_local_with(&self, local: impl Fn(PolicyId) -> bool) -> bool {
        let local_floor = |id: Option<PolicyId>| id.is_none_or(&local);
        self.presence()
            || self.scope == Scope::PerSession
                && self.policies.write_ceiling.is_none()
                && self.policies.authorized_writers.is_none()
                && local_floor(self.policies.declared_floor)
                && local_floor(self.policies.existence)
                && self.fields.values().all(|field| {
                    local_floor(field.floor)
                        && field.write_ceiling.is_none()
                        && field.ty.requires_integrity.is_none()
                })
    }
}

tagged! {
    RelationSource {
        0 => Stored,
        1 => Derived { query: QueryId, key: Vec<FieldId>, kind: DerivedKind },
        2 => Interface { collection: CollectionSource, interface: InterfaceId,
                         fields: PlanMap<FieldId, ExportFieldId> },
        3 => Occurrences { member: FieldId, order: FieldId },
    }
}

tagged! {
    DerivedKind {
        0 => Grouped,
        1 => PerRow,
        2 => Kept,
    }
}

tagged! {
    IndexDef {
        0 => Ordered { keys: Vec<OrderKey> },
        1 => Text { site: SiteId, fields: Vec<TextSearchField>, filter: Option<FunctionId> },
        2 => Vector { site: SiteId, key: FieldId, metric: Metric, filter: Option<FunctionId> },
        3 => Inverse { reference: FieldId },
        4 => Owner,
        5 => Search { site: SiteId, key: FunctionId, filter: Option<FunctionId>,
                      parts: Vec<FunctionId>, spec: SearchSpec },
    }
}

record! {
    TextSearchField {
        column: FieldId,
        weight: Number,
    }
}

tagged! {
    Metric {
        0 => Cosine,
        1 => Euclidean,
    }
}

tagged! {
    #[derive(Copy)]
    WishSource { 0 => Space, 1 => Home }
}

record! {
    WishSpec { source: WishSource, name: Text }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InputDef {
    pub ty: TypeId,
    pub kind: InputKind,
    pub default: Option<ConstantId>,
    pub requires_integrity: Option<PolicyId>,
    pub wish: Option<WishSpec>,
    pub scope: Option<Scope>,
}

// The extension precedes the input kind, whose tags are disjoint. Inputs
// without a scope or wish use the short encoding.
impl Wire for InputDef {
    fn write(&self, w: &mut Writer) -> Result<(), CodecError> {
        w.nested(|w| {
            self.ty.write(w)?;
            if self.wish.is_some() || self.scope.is_some() {
                w.tag(0xfe)?;
                self.wish.write(w)?;
                self.scope.write(w)?;
            }
            self.kind.write(w)?;
            self.default.write(w)?;
            self.requires_integrity.write(w)
        })
    }
    fn read(r: &mut Reader<'_>) -> codec::Read<Self> {
        r.nested(|r| {
            let ty = Wire::read(r)?;
            let (wish, scope) = if r.peek_tag() == Some(0xfe) {
                r.tag()?;
                let pair = (Option::<WishSpec>::read(r)?, Option::<Scope>::read(r)?);
                if pair == (None, None) {
                    return Err(r.fail(CodecError::InvalidInteger));
                }
                pair
            } else {
                (None, None)
            };
            Ok(Self {
                ty,
                wish,
                scope,
                kind: Wire::read(r)?,
                default: Wire::read(r)?,
                requires_integrity: Wire::read(r)?,
            })
        })
    }
}

tagged! {
    InputKind {
        0 => Value,
        1 => Reference { reads: PlanKeys<FieldId>, writes: PlanKeys<FieldId> },
        2 => Query { parameters: Vec<Parameter> },
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    Constant {
        0 => Value { ty: TypeId, value: Literal },
        1 => Regex { source: Text, global: bool, ignore_case: bool, multiline: bool,
                      dot_all: bool, unicode: bool },
        2 => RegexSets { source: Text, global: bool, ignore_case: bool, multiline: bool,
                          dot_all: bool },
        3 => Json { ty: TypeId, shape: JsonShape },
    }
}

tagged! {
    /// The JSON form of a type. It holds the field names and literal values
    /// that the type table omits. Another shape is named by its constant,
    /// which precedes this one.
    #[derive(Ord, PartialOrd)]
    JsonShape {
        // Every value of a scalar or enum type, or of the type of `null`.
        0 => Scalar,
        // Only the listed values of a scalar type.
        1 => Literals { values: Vec<Literal> },
        2 => Array { element: ConstantId },
        3 => Optional { value: ConstantId },
        // Fields by record slot, in ascending order of their names.
        4 => Record { fields: Vec<JsonField> },
        // A JSON array with one element for each record slot.
        5 => Tuple { elements: Vec<ConstantId> },
        // The first case that has a scalar value reads it.
        6 => Union { cases: Vec<ConstantId> },
        // Records that a required string field tells apart.
        7 => Tagged { tag: Text, cases: Vec<ConstantId> },
        // Case 0 of the type is `null`, and case 1 has this shape.
        8 => Nullable { value: ConstantId },
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    JsonField {
        name: Text,
        shape: ConstantId,
    }
}

impl Constant {
    /// Returns the literal and its canonical ECMAScript flags. The two wire
    /// tags make Unicode and Unicode sets mutually exclusive.
    pub fn regexp(&self) -> Option<(&Text, Vec<u16>)> {
        let (source, global, ignore_case, multiline, dot_all, unicode, sets) = match self {
            Self::Regex {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
                unicode,
            } => (
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
                *unicode,
                false,
            ),
            Self::RegexSets {
                source,
                global,
                ignore_case,
                multiline,
                dot_all,
            } => (source, global, ignore_case, multiline, dot_all, false, true),
            Self::Value { .. } | Self::Json { .. } => return None,
        };
        let flags = [
            (b'g', *global),
            (b'i', *ignore_case),
            (b'm', *multiline),
            (b's', *dot_all),
            (b'u', unicode),
            (b'v', sets),
        ]
        .into_iter()
        .filter_map(|(flag, on)| on.then_some(u16::from(flag)))
        .collect();
        Some((source, flags))
    }
}

tagged! {
    /// Data literals, including the values used as stored defaults.
    #[derive(Ord, PartialOrd)]
    Literal {
        0 => Unit,
        1 => Bool { value: bool },
        2 => Number { value: Number },
        3 => Int { value: i64 },
        4 => Decimal { coefficient: i64, scale: u32 },
        5 => String { value: Text },
        6 => Bytes { value: Bytes },
        8 => Time { ticks: i64 },
        9 => Date { days: i64 },
        10 => Opaque { value: Bytes },
        11 => Enum { tag: u32 },
        12 => Record { fields: Vec<LiteralField> },
        13 => Union { tag: u32, payload: Box<Literal> },
        14 => Array { elements: Vec<Literal> },
        15 => None,
        16 => Some { value: Box<Literal> },
        17 => Vector { origin: VectorOrigin, components: Vec<Component> },
        // Tag 18 is reserved.
        19 => Null,
    } validate validate_record_fields
}

impl Literal {
    fn validate_record_fields(&self) -> Result<(), CodecError> {
        if let Self::Record { fields } = self
            && let Some(index) = first_duplicate(fields.iter().map(|field| field.field))
        {
            return Err(CodecError::DuplicateField(codec::detail(
                fields[index].field,
            )));
        }
        Ok(())
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    LiteralField {
        field: u32,
        value: Literal,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    VectorOrigin {
        0 => Numbers,
        1 => Model { digest: [u8; 32] },
    }
}

record! {
    HandlerDef {
        function: FunctionId,
        argument_row_type: TypeId,
        result: TypeId,
        state: PlanTable<ParameterId, InputId>,
        exported_verb: Option<VerbId>,
        bound: bool,
        effects: EffectSummary,
    }
}

record! {
    EffectDef {
        sink: Text,
        request: FunctionId,
        response: TypeId,
        repeatable: bool,
        receiver: HandlerId,
        request_label: LabelExpr,
    }
}

record! {
    SubPlanUse {
        site: SiteId,
        target: SubPlanTarget,
        bindings: PlanTable<InputId, Binding>,
        mode: SubPlanMode,
    }
}

tagged! {
    SubPlanTarget {
        0 => Plan { hash: PlanHash },
        1 => Reference { interface: InterfaceId },
    }
}

tagged! {
    SubPlanMode {
        0 => Once,
        1 => PerRow { query: QueryId },
    }
}

tagged! {
    Binding {
        0 => Input { input: InputId },
        1 => Constant { constant: ConstantId },
        2 => Compute { function: FunctionId },
        3 => Query { query: QueryId, captured: PlanMap<ParameterId, Binding> },
        4 => Column { field: FieldId },
        5 => FieldRef { row: FieldId, field: FieldId },
        6 => Collection { relation: RelationId },
        7 => Verb { handler: HandlerId, state: PlanMap<ParameterId, Binding> },
        8 => Output { instance: SubPlanUseId, view: ViewId },
    }
}

record! {
    /// The physical key for a query expression in the interface (PLAN-101).
    IndexRead {
        relation: RelationId,
        index: SearchIndexId,
    }
}

record! {
    /// Ordered initial records for a stored collection (LANG-14).
    CollectionDefault {
        input: InputId,
        rows: Vec<Literal>,
    }
}

/// A named presentation has a canonical identity independent of its view ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiTarget(String);

impl UiTarget {
    /// A web client prefers this named presentation over the default `[UI]`.
    pub const WEB: &'static str = "[UI.web]";

    /// Resolves a static member of the authoring module's `UI` binding.
    pub fn member(member: &str) -> Option<Self> {
        (member.len() <= 64
            && member.starts_with(|c: char| c.is_ascii_alphabetic())
            && member
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then(|| Self(format!("[UI.{member}]")))
    }

    /// Canonical export name in locks, addresses and descriptions.
    pub fn name(&self) -> &str {
        &self.0
    }

    /// Parses a complete named presentation key.
    pub fn from_export(name: &str) -> Option<Self> {
        Self::member(name.strip_prefix("[UI.")?.strip_suffix(']')?)
    }
}

impl Wire for UiTarget {
    fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
        self.0.write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
        Self::from_export(&String::read(reader)?)
            .ok_or_else(|| reader.fail(CodecError::InvalidText))
    }
}

/// Portable exports and work by relation, handler input, and expression site.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InterfaceDef {
    /// Installed instance input supplying exports absent from this plan.
    pub delegate: Option<InputId>,
    /// Private member template used only when this plan is itself embedded.
    pub delegate_mount: Option<ViewId>,
    /// Named template roots distinct from the default view.
    pub presentations: PlanMap<ViewId, UiTarget>,
    /// Each query ID names the complete expression, including its filter,
    /// comparator and bounds. Several expressions may use one index.
    pub index_reads: PlanMap<QueryId, IndexRead>,
    pub module_policies: PlanMap<[u8; 32], ModulePolicy>,
    pub transformations: PlanMap<FunctionId, Transformation>,
    /// Field names are local to each record type. Consumers use the names
    /// to translate a structural subset between independent plans.
    pub record_names: PlanMap<TypeId, Vec<Text>>,
    /// The names of each exported verb's arguments, in the order of their
    /// numbers. The compiler numbers arguments in the order of their names,
    /// so a number belongs to one plan and two plans match arguments by name
    /// (XSPACE-38). A verb without arguments has no entry. Neither has any
    /// verb in a plan of a compiler that did not state the names.
    pub verb_arguments: PlanMap<VerbId, Vec<Text>>,
    /// The same names for the verbs of the interfaces that the plan requires
    /// or provides.
    pub member_arguments: PlanMap<InterfaceId, PlanMap<VerbId, Vec<Text>>>,
    /// Each row contributes an element, including when there are zero rows.
    pub sequences: PlanKeys<ViewId>,
    pub outputs: PlanTable<ViewId, ExportOutput>,
    pub queries: PlanMap<ExportQueryId, ExportQuery>,
    pub verbs: PlanTable<VerbId, ExportVerb>,
    /// Handlers that require ownership at admission and commit (SHARE-23).
    pub owner_handlers: PlanKeys<HandlerId>,
    /// Handlers returning Opened<T>. Their runtime result is the reference T.
    pub opened_handlers: PlanKeys<HandlerId>,
    pub collection_defaults: PlanMap<RelationId, CollectionDefault>,
    /// Handlers that admit the `sender` role (SHARE-14).
    pub sender_handlers: PlanKeys<HandlerId>,
    /// A stored field behind a scalar output. Writable exports bind the
    /// checked writable input, read-only exports bind the read reference.
    pub text_exports: PlanMap<ViewId, InputId>,
    /// Instance arguments that bind a verb to the captured occurrence.
    pub verb_captures: PlanMap<SubPlanUseId, PlanMap<InputId, VerbCapture>>,
    /// The export that supplies each member input of a mounted child.
    pub member_inputs: PlanMap<InputId, MemberInput>,
    /// Integrity checks on referenced event data, before dispatch.
    pub member_requirements: PlanMap<HandlerId, PlanMap<FieldId, MemberRequirement>>,
    /// Trusted gestures required for the exact event at handler admission.
    pub trusted_actions: PlanMap<HandlerId, PolicyId>,
    /// Trusted-action writer alternatives and bound writers of fields with a UI contract.
    pub reviewed_writers: PlanKeys<HandlerId>,
    /// Direct reads at a pattern application site.
    pub ref_sites: PlanMap<SubPlanUseId, Binding>,
    /// A call can select a named text export instead of mounting the UI.
    pub ref_outputs: PlanMap<SubPlanUseId, ExportFieldId>,
    /// Local value inputs for a provider's public pattern input names.
    pub ref_inputs: PlanMap<ExportFieldId, InputId>,
    /// Write-through dispatch is distinct from a provider's named verbs.
    pub member_setters: PlanMap<InterfaceId, PlanMap<VerbId, MemberSetter>>,
    /// Local rows with listing-only omission permission.
    pub listing_relations: PlanKeys<RelationId>,
    /// Exports whose provider permits omission in a listing only.
    pub listing_exports: PlanKeys<ViewId>,
    /// The source edge after which a listing requests omission.
    pub listing_reads: PlanMap<QueryId, NodeId>,
    /// Required confidentiality on incoming event fields.
    pub event_floors: PlanMap<HandlerId, PlanMap<FieldId, PolicyId>>,
    /// Bound editors within conditional templates.
    pub region_editors: PlanMap<TemplateId, PlanMap<HoleId, InputId>>,
    /// Scope overrides keyed by the owning row and column.
    pub field_scopes: PlanMap<FieldUse, Scope>,
    /// Bound editor holes on the main template.
    pub text_editors: PlanMap<ViewId, PlanMap<HoleId, InputId>>,
    /// Text members of each minimum interface, with their write requirement.
    pub text_contracts: PlanMap<InterfaceId, PlanMap<ExportFieldId, bool>>,
    pub provides: PlanTable<InterfaceId, MinimumInterface>,
    pub requires: PlanTable<InterfaceId, MinimumInterface>,
    pub relation_work: PlanMap<RelationId, WorkCounts>,
    pub collection_reads: PlanMap<HandlerId, PlanMap<InputId, CollectionRead>>,
    pub collection_read_sites: PlanMap<SiteId, CollectionRead>,
    pub relation_work_sites: PlanMap<SiteId, WorkCounts>,
    /// The text fields in which a press on a control leaves its evidence
    /// (LABEL-129).
    pub commands: PlanMap<CommandControl, PlanKeys<FieldUse>>,
    /// The source states that a runtime update never loosens this pattern
    /// (LIFE-91).
    pub never_relax: bool,
}

impl InterfaceDef {
    /// Whether a press on this control leaves its evidence in this field.
    pub fn commands_in(&self, control: &CommandControl, column: &FieldUse) -> bool {
        let columns = self.commands.get(control);
        columns.is_some_and(|columns| columns.contains(column))
    }
}

impl MinimumInterface {
    /// The web presentation also has a query declaration, with no caller argument.
    pub fn has_member_queries(&self) -> bool {
        self.queries.values().any(|q| !q.parameters.is_empty())
    }
}

impl InterfaceDef {
    /// A declaration of any kind prevents lookup of the same member downstream.
    pub fn declares_member(&self, name: &ExportName) -> bool {
        self.outputs.values().any(|f| f.name.accepts(name))
            || self.verbs.values().any(|v| v.name.accepts(name))
            || self.queries.values().any(|q| q.name.accepts(name))
    }

    /// The explicit web root, before any fallback to the default view.
    pub fn web_presentation(&self) -> Option<ViewId> {
        self.presentations
            .iter()
            .find_map(|(&id, target)| (target.name() == UiTarget::WEB).then_some(id))
    }
}

/// Whether the rows that a collection starts with can hold this type. It is a
/// plain scalar, or one that can also be `null`.
pub fn is_plain_scalar(types: &[TypeDef], ty: TypeId) -> bool {
    let scalar = |ty: TypeId| {
        matches!(
            types.get(ty.0 as usize),
            Some(TypeDef::Bool | TypeDef::String | TypeDef::Number | TypeDef::Enum { .. })
        )
    };
    let null = |ty: TypeId| matches!(types.get(ty.0 as usize), Some(TypeDef::Null));
    match types.get(ty.0 as usize) {
        Some(TypeDef::Union { cases }) => {
            cases.len() == 2
                && cases.values().any(|&case| null(case))
                && cases.values().any(|&case| scalar(case))
        }
        _ => scalar(ty),
    }
}

/// What the declarations of a place say about its readers without naming the
/// acting person.
pub struct CommonReaders {
    /// The policies that do not name that person.
    pub policies: Vec<PolicyId>,
    /// Whether these are all such readers. A policy that names the person can have
    /// another clause too, and its resolved label does not show the two apart.
    pub complete: bool,
}

impl ExecutablePlan {
    /// Whether the plan stores a field whose own type is optional. The compiler
    /// marks the field as optional instead.
    pub fn wraps_stored_field(&self) -> bool {
        let stored = |def: &&RelationDef| def.source == RelationSource::Stored;
        let mut fields =
            (self.relations.values().filter(stored)).flat_map(|def| def.fields.values());
        fields.any(|field| field.ty.held(&self.types).ty != field.ty.ty)
    }

    /// Whether different people can write the same place.
    pub fn shared_place(&self, relation: RelationId, field: Option<FieldId>) -> bool {
        self.relations.get(&relation).is_some_and(|definition| {
            definition.scope == Scope::PerSpace
                && field.is_none_or(|field| {
                    let column = FieldUse { relation, field };
                    let scope = self.interface.field_scopes.get(&column);
                    scope.is_none_or(|scope| *scope == Scope::PerSpace)
                })
        })
    }

    /// Whether a write can depend on the value that it replaces.
    ///
    /// An edit of a collaborative text tells something of the text before it.
    /// A shared declaration can bind its readers to the person who stored
    /// the value. When `replaces_unseen` holds, admission checks whether
    /// the decision to write fits whoever may know of the row (LABEL-131).
    /// A list's write ceiling also bounds membership (LABEL-80). If it names
    /// the acting person, the bound at this write can differ from the one
    /// at the previous write. A field's own ceiling does not bound membership.
    pub fn observes_replaced(&self, relation: RelationId, field: FieldId) -> bool {
        let definition = self.relations.get(&relation);
        let written = definition.and_then(|d| Some((d, d.fields.get(&field)?)));
        let Some((definition, column)) = written else {
            return true;
        };
        let bounds = [
            definition.policies.existence,
            definition.policies.declared_floor,
            definition.policies.write_ceiling,
            column.floor,
        ];
        column.storage == StorageClass::CollaborativeText
            || self.shared_place(relation, Some(field))
                && bounds.into_iter().flatten().any(|id| {
                    let policy = self.policies.get(&id);
                    policy.is_none_or(|policy| policy.confidentiality.names_actor())
                })
    }

    /// The readers of a shared field or row that bind to the acting person
    /// at the write (LABEL-130). A personal field uses its resolved label.
    pub fn stored_readers(
        &self,
        relation: RelationId,
        field: Option<FieldId>,
    ) -> impl Iterator<Item = PolicyId> + '_ {
        self.readers_for_write(relation, field, true)
    }

    /// The declarations that a write binds to its author. A row that already
    /// carries its collection's readers keeps them when another person edits it.
    pub fn readers_for_write(
        &self,
        relation: RelationId,
        field: Option<FieldId>,
        bind_collection: bool,
    ) -> impl Iterator<Item = PolicyId> + '_ {
        let declared = self
            .relations
            .get(&relation)
            .filter(|_| self.shared_place(relation, field))
            .map(|definition| match field {
                Some(field) => [
                    definition.policies.declared_floor.filter(|floor| {
                        bind_collection || Some(*floor) != definition.policies.existence
                    }),
                    definition.fields.get(&field).and_then(|field| field.floor),
                ],
                None => [definition.policies.existence, None],
            });
        declared.into_iter().flatten().flatten().filter(move |id| {
            let policy = self.policies.get(id);
            policy.is_some_and(|policy| policy.confidentiality.names_actor())
        })
    }

    /// Whether a write to the field can put a value in place of another
    /// person's and depend on nothing of it, not even on its label. An edit of
    /// a collaborative text depends on the text before it, and the field keeps
    /// the history of its text.
    pub fn replaces_unseen(&self, relation: RelationId, field: FieldId) -> bool {
        let definition = self.relations.get(&relation);
        let column = definition.and_then(|definition| definition.fields.get(&field));
        column.is_some_and(|column| column.storage != StorageClass::CollaborativeText)
            && self.stored_readers(relation, Some(field)).next().is_some()
    }

    /// The declared readers of a shared row or field that are the same for every
    /// reader, if a declaration there names the acting person. Returns nothing
    /// where none does, or where nobody else can write.
    pub fn common_readers(
        &self,
        relation: RelationId,
        field: Option<FieldId>,
    ) -> Option<CommonReaders> {
        let definition = self.relations.get(&relation)?;
        let floor = match field {
            Some(field) => definition.fields.get(&field)?.floor,
            None => None,
        };
        let bounds = [
            definition.policies.existence,
            definition.policies.declared_floor,
            definition.policies.write_ceiling,
            floor,
        ];
        let clauses = |id: &PolicyId| &self.policies[id].confidentiality.clauses;
        let (named, policies): (Vec<_>, Vec<_>) = (bounds.into_iter().flatten())
            .partition(|id| clauses(id).iter().any(PolicyClause::names_actor));
        let complete = (named.iter()).all(|id| clauses(id).iter().all(PolicyClause::names_actor));
        let shared = !named.is_empty() && self.shared_place(relation, field);
        shared.then_some(CommonReaders { policies, complete })
    }

    /// The policies that say who may write a field: its own, and the one of the
    /// list that has it.
    pub fn writer_policies(&self, column: &FieldUse) -> impl Iterator<Item = PolicyId> + use<> {
        let relation = self.relations.get(&column.relation);
        let field = relation.and_then(|relation| relation.fields.get(&column.field));
        let own = field.and_then(|field| field.write_ceiling);
        let rows = relation.and_then(|relation| relation.policies.authorized_writers);
        own.into_iter().chain(rows)
    }

    /// Every shared editor, by the template and the hole of its value, with the
    /// input that it edits.
    pub fn shared_editors(&self) -> impl Iterator<Item = (TemplateId, HoleId, InputId)> {
        let main = (self.interface.text_editors.iter())
            .filter_map(|(view, holes)| Some((self.views.get(view)?.template?, holes)));
        let parts = self.interface.region_editors.iter();
        main.chain(parts.map(|(&template, holes)| (template, holes)))
            .flat_map(|(template, holes)| holes.iter().map(move |(&h, &i)| (template, h, i)))
    }

    /// The input that the shared editor at one hole of a template edits.
    pub fn shared_editor(&self, template: TemplateId, hole: HoleId) -> Option<InputId> {
        let holes = match self.interface.region_editors.get(&template) {
            Some(holes) => holes,
            None => {
                let view = self.templates.get(&template)?.view;
                if self.views.get(&view)?.template != Some(template) {
                    return None;
                }
                self.interface.text_editors.get(&view)?
            }
        };
        holes.get(&hole).copied()
    }

    /// Whether a value of the type can itself be a text.
    pub fn is_text(&self, ty: TypeId) -> bool {
        let mut seen = PlanKeys::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.types.get(ty.0 as usize) {
                Some(TypeDef::String) => return true,
                Some(TypeDef::Optional { value }) => pending.push(*value),
                Some(TypeDef::Union { cases }) => pending.extend(cases.values().copied()),
                _ => {}
            }
        }
        false
    }

    /// Whether every value of the type is self-contained data, with no
    /// reference, file, vector or function inside it.
    pub fn is_data(&self, ty: TypeId) -> bool {
        let mut seen = PlanKeys::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match self.types.get(ty.0 as usize) {
                Some(
                    TypeDef::Bool
                    | TypeDef::Number
                    | TypeDef::Int
                    | TypeDef::Decimal { .. }
                    | TypeDef::String
                    | TypeDef::Bytes
                    | TypeDef::Principal
                    | TypeDef::Time
                    | TypeDef::Date
                    | TypeDef::Null
                    | TypeDef::Enum { .. },
                ) => {}
                Some(TypeDef::Record { fields }) => {
                    pending.extend(fields.values().map(|field| field.ty));
                }
                Some(TypeDef::Union { cases }) => pending.extend(cases.values().copied()),
                Some(
                    TypeDef::Array { element: inner }
                    | TypeDef::Set { element: inner }
                    | TypeDef::Optional { value: inner },
                ) => pending.push(*inner),
                Some(TypeDef::Map { key, value }) => pending.extend([*key, *value]),
                _ => return false,
            }
        }
        true
    }

    /// Returns the row type of a type that stands for the rows of a list.
    pub fn row_list(&self, ty: TypeId) -> Option<TypeId> {
        let def = |ty: TypeId| self.types.get(ty.0 as usize);
        let kind = match def(ty)? {
            TypeDef::Array { element } => def(*element)?,
            collection => collection,
        };
        match (def(ty)?, kind) {
            (
                TypeDef::Array { .. },
                TypeDef::Reference {
                    kind: RefKind::RowRef { row_type },
                },
            )
            | (
                TypeDef::Reference { .. },
                TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                },
            ) => Some(*row_type),
            _ => None,
        }
    }

    /// Returns the row type of an input that stands for a stored list. A list
    /// that the instance keeps itself has a default.
    pub fn list_input(&self, input: InputId) -> Option<TypeId> {
        let input = self.inputs.get(&input)?;
        let array = matches!(self.types.get(input.ty.0 as usize)?, TypeDef::Array { .. });
        self.row_list(input.ty)
            .filter(|_| !array || input.default.is_some())
    }

    /// A linked provider uses its local contract ID for the member's empty
    /// row. Only this private list can embed the named web root directly.
    pub fn web_member_template(&self, id: ViewId) -> Option<TemplateId> {
        let interface = &self.interface;
        let contract = interface.provides.get(&InterfaceId(id.0))?;
        let query = contract.queries.get(&ExportQueryId(id.0))?;
        let member = self.views.get(&id)?;
        if query.name.current.index_key() != b"[UI]"
            || query.row_type != member.row_type
            || !query.parameters.is_empty()
            || !self.queries.get(&member.query)?.parameters.is_empty()
            || interface.presentations.contains_key(&id)
            || interface.outputs.contains_key(&id)
            || interface.queries.contains_key(&ExportQueryId(id.0))
        {
            return None;
        }
        let template = member.template?;
        let TemplateNode::List { view, item, .. } = &self.templates.get(&template)?.root else {
            return None;
        };
        (interface.presentations.get(view)?.name() == UiTarget::WEB
            && self.views.get(view)?.template == Some(*item))
        .then_some(template)
    }
}

impl Wire for InterfaceDef {
    fn write(&self, writer: &mut Writer) -> Result<(), CodecError> {
        writer.nested(|writer| {
            self.outputs.write(writer)?;
            self.queries.write(writer)?;
            self.verbs.write(writer)?;
            self.provides.write(writer)?;
            self.requires.write(writer)?;
            self.relation_work.write(writer)?;
            self.collection_reads.write(writer)
        })?;
        if !self.collection_read_sites.is_empty() || !self.relation_work_sites.is_empty() {
            writer.tag(0xfe)?;
            self.collection_read_sites.write(writer)?;
            self.relation_work_sites.write(writer)?;
        }
        if !self.sender_handlers.is_empty() {
            writer.tag(0xfd)?;
            self.sender_handlers.write(writer)?;
        }
        if !self.text_exports.is_empty()
            || !self.text_editors.is_empty()
            || !self.text_contracts.is_empty()
        {
            writer.tag(0xfc)?;
            self.text_exports.write(writer)?;
            self.text_editors.write(writer)?;
            self.text_contracts.write(writer)?;
        }
        if !self.listing_relations.is_empty()
            || !self.listing_exports.is_empty()
            || !self.listing_reads.is_empty()
            || !self.member_setters.is_empty()
            || !self.trusted_actions.is_empty()
            || !self.member_requirements.is_empty()
            || !self.verb_captures.is_empty()
            || !self.event_floors.is_empty()
            || !self.region_editors.is_empty()
            || !self.field_scopes.is_empty()
        {
            writer.tag(0xfb)?;
            self.listing_relations.write(writer)?;
            self.listing_exports.write(writer)?;
            self.listing_reads.write(writer)?;
            self.member_setters.write(writer)?;
            self.trusted_actions.write(writer)?;
            self.member_requirements.write(writer)?;
            self.verb_captures.write(writer)?;
            self.event_floors.write(writer)?;
            self.region_editors.write(writer)?;
            self.field_scopes.write(writer)?;
        }
        if !self.module_policies.is_empty() {
            writer.tag(0xfa)?;
            self.module_policies.write(writer)?;
            self.transformations.write(writer)?;
        } else if !self.transformations.is_empty() {
            return Err(CodecError::InvalidInteger);
        }
        if !self.reviewed_writers.is_empty()
            || !self.ref_sites.is_empty()
            || !self.ref_inputs.is_empty()
        {
            writer.tag(0xf9)?;
            self.reviewed_writers.write(writer)?;
            self.ref_sites.write(writer)?;
            self.ref_outputs.write(writer)?;
            self.ref_inputs.write(writer)?;
        }
        if !self.owner_handlers.is_empty() {
            writer.tag(0xf8)?;
            self.owner_handlers.write(writer)?;
        }
        if !self.index_reads.is_empty() {
            writer.tag(0xf7)?;
            self.index_reads.write(writer)?;
        }
        if !self.opened_handlers.is_empty() {
            writer.tag(0xf6)?;
            self.opened_handlers.write(writer)?;
        }
        if !self.collection_defaults.is_empty() {
            writer.tag(0xf5)?;
            self.collection_defaults.write(writer)?;
        }
        if !self.presentations.is_empty() {
            writer.tag(0xf4)?;
            self.presentations.write(writer)?;
        }
        if let Some(input) = self.delegate {
            writer.tag(0xf3)?;
            input.write(writer)?;
            self.delegate_mount.write(writer)?;
        } else if self.delegate_mount.is_some() {
            return Err(CodecError::InvalidInteger);
        }
        if !self.record_names.is_empty() || !self.sequences.is_empty() {
            writer.tag(0xf2)?;
            self.record_names.write(writer)?;
            self.sequences.write(writer)?;
        }
        if !self.member_inputs.is_empty() {
            writer.tag(0xf1)?;
            self.member_inputs.write(writer)?;
        }
        if !self.commands.is_empty() {
            writer.tag(0xf0)?;
            self.commands.write(writer)?;
        }
        if !self.verb_arguments.is_empty() || !self.member_arguments.is_empty() {
            writer.tag(0xef)?;
            self.verb_arguments.write(writer)?;
            self.member_arguments.write(writer)?;
        }
        if self.never_relax {
            writer.tag(0xee)?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> codec::Read<Self> {
        let mut interface = reader.nested(|reader| {
            Ok(Self {
                outputs: Wire::read(reader)?,
                queries: Wire::read(reader)?,
                verbs: Wire::read(reader)?,
                provides: Wire::read(reader)?,
                requires: Wire::read(reader)?,
                relation_work: Wire::read(reader)?,
                collection_reads: Wire::read(reader)?,
                ..Self::default()
            })
        })?;
        // A complete plan's debug suffix starts with 0 or 1.
        if reader.peek_tag() == Some(0xfe) {
            reader.tag()?;
            interface.collection_read_sites = Wire::read(reader)?;
            interface.relation_work_sites = Wire::read(reader)?;
            if interface.collection_read_sites.is_empty()
                && interface.relation_work_sites.is_empty()
            {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xfd) {
            reader.tag()?;
            interface.sender_handlers = Wire::read(reader)?;
            if interface.sender_handlers.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xfc) {
            reader.tag()?;
            interface.text_exports = Wire::read(reader)?;
            interface.text_editors = Wire::read(reader)?;
            interface.text_contracts = Wire::read(reader)?;
            if interface.text_exports.is_empty()
                && interface.text_editors.is_empty()
                && interface.text_contracts.is_empty()
            {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xfb) {
            reader.tag()?;
            interface.listing_relations = Wire::read(reader)?;
            interface.listing_exports = Wire::read(reader)?;
            interface.listing_reads = Wire::read(reader)?;
            interface.member_setters = Wire::read(reader)?;
            interface.trusted_actions = Wire::read(reader)?;
            interface.member_requirements = Wire::read(reader)?;
            interface.verb_captures = Wire::read(reader)?;
            interface.event_floors = Wire::read(reader)?;
            interface.region_editors = Wire::read(reader)?;
            interface.field_scopes = Wire::read(reader)?;
            if interface.listing_relations.is_empty()
                && interface.listing_exports.is_empty()
                && interface.listing_reads.is_empty()
                && interface.member_setters.is_empty()
                && interface.trusted_actions.is_empty()
                && interface.member_requirements.is_empty()
                && interface.verb_captures.is_empty()
                && interface.event_floors.is_empty()
                && interface.region_editors.is_empty()
                && interface.field_scopes.is_empty()
            {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xfa) {
            reader.tag()?;
            interface.module_policies = Wire::read(reader)?;
            interface.transformations = Wire::read(reader)?;
            if interface.module_policies.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf9) {
            reader.tag()?;
            interface.reviewed_writers = Wire::read(reader)?;
            interface.ref_sites = Wire::read(reader)?;
            interface.ref_outputs = Wire::read(reader)?;
            interface.ref_inputs = Wire::read(reader)?;
            if interface.reviewed_writers.is_empty()
                && interface.ref_sites.is_empty()
                && interface.ref_inputs.is_empty()
            {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf8) {
            reader.tag()?;
            interface.owner_handlers = Wire::read(reader)?;
            if interface.owner_handlers.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf7) {
            reader.tag()?;
            interface.index_reads = Wire::read(reader)?;
            if interface.index_reads.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf6) {
            reader.tag()?;
            interface.opened_handlers = Wire::read(reader)?;
            if interface.opened_handlers.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf5) {
            reader.tag()?;
            interface.collection_defaults = Wire::read(reader)?;
            if interface.collection_defaults.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf4) {
            reader.tag()?;
            interface.presentations = Wire::read(reader)?;
            if interface.presentations.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf3) {
            reader.tag()?;
            interface.delegate = Some(Wire::read(reader)?);
            interface.delegate_mount = Wire::read(reader)?;
        }
        if reader.peek_tag() == Some(0xf2) {
            reader.tag()?;
            interface.record_names = Wire::read(reader)?;
            interface.sequences = Wire::read(reader)?;
            if interface.record_names.is_empty() && interface.sequences.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf1) {
            reader.tag()?;
            interface.member_inputs = Wire::read(reader)?;
            if interface.member_inputs.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xf0) {
            reader.tag()?;
            interface.commands = Wire::read(reader)?;
            if interface.commands.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xef) {
            reader.tag()?;
            interface.verb_arguments = Wire::read(reader)?;
            interface.member_arguments = Wire::read(reader)?;
            if interface.verb_arguments.is_empty() && interface.member_arguments.is_empty() {
                return Err(reader.fail(CodecError::InvalidInteger));
            }
        }
        if reader.peek_tag() == Some(0xee) {
            reader.tag()?;
            interface.never_relax = true;
        }
        Ok(interface)
    }
}

record! {
    MemberSetter {
        field: ExportFieldId,
        verb: ContractVerb,
    }
}

record! {
    MemberInput {
        instance: InputId,
        export: ExportFieldId,
    }
}

record! {
    MemberRequirement {
        via: FieldId,
        interface: InterfaceId,
        export: ExportFieldId,
        policy: PolicyId,
    }
}

record! {
    VerbCapture {
        handler: HandlerId,
        input: InputId,
    }
}

record! {
    ExportOutput {
        name: ExportName,
        row_type: TypeId,
        fields: PlanTable<ExportFieldId, ExportField>,
        label: LabelExpr,
    }
}

/// The reserved title symbol is part of the stable export name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputKind {
    Value,
    Title,
}

impl ExportOutput {
    pub fn kind(&self) -> OutputKind {
        if self.name.current.index_key() == b"[TITLE]" {
            OutputKind::Title
        } else {
            OutputKind::Value
        }
    }
}

record! {
    ExportField {
        name: ExportName,
        field: FieldId,
        ty: FieldType,
    }
}

record! {
    ExportName {
        current: Text,
        former: PlanKeys<Text>,
    }
}

impl ExportName {
    /// A provider can retain a reader's name as a declared alias (DATA-34).
    pub fn accepts(&self, reader: &Self) -> bool {
        self.current == reader.current || self.former.contains(&reader.current)
    }
}

record! {
    ExportQuery {
        name: ExportName,
        query: QueryId,
        parameters: Vec<Parameter>,
        row_type: TypeId,
        work: WorkCounts,
    }
}

record! {
    ExportVerb {
        name: ExportName,
        handler: HandlerId,
        argument_row_type: TypeId,
        result: TypeId,
        effects: EffectSummary,
        caller_requirements: Option<PolicyId>,
        work: WorkCounts,
    }
}

record! {
    MinimumInterface {
        inputs: PlanTable<ExportFieldId, ContractField>,
        outputs: PlanTable<ExportFieldId, ContractField>,
        queries: PlanTable<ExportQueryId, ContractQuery>,
        verbs: PlanTable<VerbId, ContractVerb>,
        allow_skip: bool,
    }
}

record! {
    ContractField {
        name: ExportName,
        ty: FieldType,
    }
}

record! {
    ContractQuery {
        name: ExportName,
        parameters: Vec<Parameter>,
        row_type: TypeId,
    }
}

record! {
    ContractVerb {
        name: ExportName,
        argument_row_type: TypeId,
        result: TypeId,
        caller_requirements: Option<PolicyId>,
    }
}

record! {
    WorkCounts {
        rows_returned: bool,
        changes_since_read: bool,
        relations_scanned: PlanKeys<RelationId>,
        reference_hops: u32,
        other_spaces: u32,
        first_result_round_trips: u32,
    }
}

tagged! {
    CollectionRead {
        0 => None,
        1 => Point,
        2 => Set,
        3 => TextSearch { relations: PlanKeys<RelationId>, indexed: bool },
        4 => VectorSearch { relations: PlanKeys<RelationId>, indexed: bool },
    }
}

record! {
    DebugInfo {
        compiler_version: String,
        files: Vec<String>,
        spans: Vec<SourceSpan>,
        diagnostics: Vec<Diagnostic>,
        author_names: PlanMap<DebugEntity, String>,
        influences: PlanMap<InstructionSite, Vec<Influence>>,
    }
}

record! {
    SourceSpan {
        file: u32,
        start: u32,
        length: u32,
    }
}

record! {
    Diagnostic {
        severity: DiagnosticSeverity,
        message: String,
        span: Option<u32>,
        related: Vec<u32>,
    }
}

tagged! {
    DiagnosticSeverity {
        0 => Error,
        1 => Notice,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    DebugEntity {
        0 => Type { ty: TypeId },
        1 => Relation { relation: RelationId },
        2 => Field { relation: RelationId, field: FieldId },
        3 => Function { function: FunctionId },
        4 => Input { input: InputId },
        5 => View { view: ViewId },
        6 => Verb { verb: VerbId },
        7 => Policy { policy: PolicyId },
    }
}

record! {
    Influence {
        span: u32,
        kind: InfluenceKind,
        call_chain: Vec<InstructionSite>,
    }
}

tagged! {
    InfluenceKind {
        0 => Value,
        1 => Destination,
        2 => Branch,
    }
}

#[cfg(test)]
mod tests;
