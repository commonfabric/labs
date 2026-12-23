//! Canonical wire primitives and the executable and debug frames.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use sha2::{Digest, Sha256};

use crate::integer;

use super::{
    Constant, DebugInfo, ExecutablePlan, FlowCheck, FlowPair, InputKind, LabelExpr, Operator, Plan,
    PlanHash, PlanMap, PlanSet, PolicyDef, PolicyId, RefKind, TemplateNode, Text, TypeDef, TypeId,
};

const MAGIC: &[u8] = b"CRPL\x01";
const DEBUG_DOMAIN: &[u8] = b"CRDB\x01";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_COUNT: usize = 65_536;
const MAX_ENTRIES: usize = 262_144;
const MAX_DEPTH: usize = 64;
const FORMAT_VERSION: u32 = 1;

// Browser install failures report only the rule. Keep large diagnostic
// payloads out of the result returned by every nested wire reader.
commonfabric_core_oplib::select_build! {
    browser {
        type Detail<T> = std::marker::PhantomData<T>;
        pub(super) fn detail<T>(_: T) -> Detail<T> { std::marker::PhantomData }
    }
    full {
        type Detail<T> = T;
        pub(super) use std::convert::identity as detail;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodecError {
    UnexpectedEnd,
    InvalidMagic,
    UnsupportedFormat,
    UnknownTag(Detail<u8>),
    InvalidInteger,
    InvalidFloat,
    InvalidText,
    UnorderedKey,
    DuplicateField(Detail<u32>),
    LimitExceeded,
    TrailingBytes,
    InvalidDebugHash,
    FunctionLocalType(Detail<TypeId>),
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Invalid compiled-row plan encoding ({self:?})")
    }
}

impl Error for CodecError {}

type Result<T> = std::result::Result<T, CodecError>;

/// A decode failure and the byte cursor within the executable payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DecodeError {
    pub rule: CodecError,
    pub offset: usize,
}

/// Encodes a flow check using the same policies and label expressions as a plan.
pub fn encode_flow_check(check: &FlowCheck) -> Result<Vec<u8>> {
    let mut writer = Writer {
        bytes: Vec::new(),
        budget: Budget::default(),
    };
    check.write(&mut writer)?;
    Ok(writer.bytes)
}

/// Limits applied while reading a canonical flow check, in addition to IR limits.
#[derive(Clone, Copy, Debug)]
pub struct FlowCheckLimits {
    /// Maximum number of policy declarations in the request.
    pub max_policies: usize,

    /// Maximum number of source and destination pairs in the request.
    pub max_pairs: usize,

    /// Maximum nodes in each source or destination expression, including joins.
    pub max_expression_terms: usize,

    /// Maximum depth of each source or destination expression, with root at zero.
    pub max_expression_depth: usize,
}

/// Reads a canonical policies section and its flow pairs under the IR limits.
pub fn decode_flow_check(bytes: &[u8]) -> Result<FlowCheck> {
    read_flow_check(bytes, None)
}

/// Reads a canonical flow check, enforcing the supplied limits before reading entries.
pub fn decode_flow_check_with_limits(bytes: &[u8], limits: FlowCheckLimits) -> Result<FlowCheck> {
    read_flow_check(bytes, Some(limits))
}

fn read_flow_check(bytes: &[u8], limits: Option<FlowCheckLimits>) -> Result<FlowCheck> {
    if bytes.len() > MAX_BYTES {
        return Err(CodecError::LimitExceeded);
    }
    let mut reader = Reader {
        flow_limits: limits,
        ..Reader::new(bytes)
    };
    let check = reader.decode::<FlowCheck>()?;
    reader.finish()?;
    Ok(check)
}

/// Encodes the sections that determine plan identity.
pub fn encode_executable(plan: &ExecutablePlan) -> Result<Vec<u8>> {
    Ok(executable_writer(plan)?.bytes)
}

/// Encodes the executable sections followed by the optional debug frame.
pub fn encode_plan(plan: &Plan) -> Result<Vec<u8>> {
    let mut writer = executable_writer(&plan.executable)?;
    writer.tag(u8::from(plan.debug.is_some()))?;
    if let Some(debug) = &plan.debug {
        let executable_hash = digest(&writer.bytes[..writer.bytes.len() - 1]);
        let start = writer.bytes.len();
        debug.write(&mut writer)?;
        let hash = debug_digest(executable_hash, &writer.bytes[start..]);
        hash.write(&mut writer)?;
    }
    Ok(writer.bytes)
}

/// Reads an executable payload and checks canonical syntax and stored types.
pub fn decode_executable(bytes: &[u8]) -> Result<ExecutablePlan> {
    decode_executable_located(bytes).map_err(|error| error.rule)
}

/// Counts the executables decoded in isolated measurements.
#[cfg(feature = "measure")]
pub static DECODES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Reads a canonical executable and retains the decoder cursor on failure.
pub fn decode_executable_located(bytes: &[u8]) -> std::result::Result<ExecutablePlan, DecodeError> {
    #[cfg(feature = "measure")]
    DECODES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut reader = executable_reader(bytes)?;
    let mut decode = || {
        let executable = reader.decode::<ExecutablePlan>()?;
        reader.finish()?;
        check_stored_types(&executable)?;
        Ok(executable)
    };
    decode().map_err(|rule| DecodeError {
        rule,
        offset: reader.position(),
    })
}

/// Hashes the original bytes only after decoding the full canonical payload.
pub fn decode_hashed_executable(
    bytes: &[u8],
) -> std::result::Result<(ExecutablePlan, PlanHash), DecodeError> {
    let plan = decode_executable_located(bytes)?;
    Ok((plan, digest(bytes)))
}

/// Reads a complete plan and checks canonical syntax, stored types, and the debug hash.
pub fn decode_plan(bytes: &[u8]) -> Result<Plan> {
    #[cfg(feature = "measure")]
    DECODES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut reader = executable_reader(bytes).map_err(|error| error.rule)?;
    let executable = reader.decode::<ExecutablePlan>()?;
    let executable_end = reader.position();
    let debug = match reader.byte()? {
        0 => None,
        1 => {
            let start = reader.position();
            let debug = reader.decode::<DebugInfo>()?;
            let end = reader.position();
            let declared_hash = reader.decode::<PlanHash>()?;
            let expected_hash = debug_digest(digest(&bytes[..executable_end]), &bytes[start..end]);
            if declared_hash != expected_hash {
                return Err(CodecError::InvalidDebugHash);
            }
            Some(debug)
        }
        tag => return Err(CodecError::UnknownTag(detail(tag))),
    };
    reader.finish()?;
    check_stored_types(&executable)?;
    Ok(Plan { executable, debug })
}

/// Returns the SHA-256 of the executable sections.
pub fn plan_hash(plan: &Plan) -> Result<PlanHash> {
    executable_hash(&plan.executable)
}

/// Returns the SHA-256 of the canonical executable payload.
pub fn executable_hash(plan: &ExecutablePlan) -> Result<PlanHash> {
    Ok(digest(&encode_executable(plan)?))
}

/// Hashes the canonical template including its event and disclosure bindings.
pub fn template_hash(template: &super::TemplateDef) -> Result<[u8; 32]> {
    let mut writer = Writer {
        bytes: b"cf-template\0".to_vec(),
        budget: Budget::default(),
    };
    template.write(&mut writer)?;
    Ok(digest(&writer.bytes).0)
}

fn digest(bytes: &[u8]) -> PlanHash {
    PlanHash(Sha256::digest(bytes).into())
}

fn debug_digest(plan: PlanHash, debug: &[u8]) -> PlanHash {
    let mut digest = Sha256::new();
    digest.update(DEBUG_DOMAIN);
    digest.update(plan.0);
    digest.update(debug);
    PlanHash(digest.finalize().into())
}

fn executable_writer(plan: &ExecutablePlan) -> Result<Writer> {
    check_format(plan.header.format_version)?;
    let mut writer = Writer {
        bytes: MAGIC.to_vec(),
        budget: Budget::default(),
    };
    plan.write(&mut writer)?;
    check_stored_types(plan)?;
    Ok(writer)
}

/// Rejects function-local types reachable through stored schema declarations.
fn check_stored_types(plan: &ExecutablePlan) -> Result<()> {
    if !plan
        .types
        .iter()
        .any(|ty| matches!(ty, TypeDef::FunctionLocal { .. }))
    {
        return Ok(());
    }
    let mut pending = Vec::new();
    for (index, ty) in plan.types.iter().enumerate() {
        if matches!(ty, TypeDef::Row { .. } | TypeDef::Reference { .. }) {
            pending.push(TypeId(index as u32));
        }
    }
    for relation in plan.relations.values() {
        pending.push(relation.row_type);
        for field in relation.fields.values() {
            pending.push(field.ty.ty);
        }
    }
    for input in plan.inputs.values() {
        pending.push(input.ty);
        if let InputKind::Query { parameters } = &input.kind {
            for param in parameters {
                pending.push(param.ty);
            }
        }
    }
    for query in plan.queries.values() {
        for param in &query.parameters {
            pending.push(param.ty);
        }
        for node in &query.nodes {
            pending.push(node.row_type);
            match &node.operator {
                Operator::Project { from, sources, .. } => {
                    pending.push(from.row_type);
                    for edge in sources {
                        pending.push(edge.row_type);
                    }
                }
                Operator::FirstRows { from, .. }
                | Operator::Sort { from, .. }
                | Operator::Lookup { from, .. }
                | Operator::Filter { from, .. }
                | Operator::Map { from, .. }
                | Operator::Group { from, .. }
                | Operator::Window { from, .. }
                | Operator::PerRow { from, .. }
                | Operator::PerRowRef { from, .. }
                | Operator::Members { from, .. }
                | Operator::Distinct { from, .. }
                | Operator::TextSearch { from, .. }
                | Operator::Nearest { from, .. }
                | Operator::RecomputedSearch { from, .. } => pending.push(from.row_type),
                Operator::Join { left, right, .. } => {
                    pending.push(left.row_type);
                    pending.push(right.row_type);
                }
                Operator::Union { sources }
                | Operator::Apply { sources, .. }
                | Operator::ApplyWithArguments { sources, .. } => {
                    for edge in sources {
                        pending.push(edge.row_type);
                    }
                }
                Operator::IndexedSearch { rows, sources, .. } => {
                    pending.push(*rows);
                    for source in sources {
                        pending.push(source.from.row_type);
                    }
                }
                Operator::Present { .. }
                | Operator::Scan { .. }
                | Operator::Input { .. }
                | Operator::PointRead { .. }
                | Operator::CollectionPointRead { .. } => {}
            }
        }
        pending.push(query.output.row_type);
    }
    for view in plan.views.values() {
        pending.push(view.row_type);
    }
    for constant in &plan.constants {
        if let Constant::Value { ty, .. } = constant {
            pending.push(*ty);
        }
    }
    for handler in plan.handlers.values() {
        pending.push(handler.argument_row_type);
        pending.push(handler.result);
    }
    for effect in plan.effects.values() {
        pending.push(effect.response);
    }
    for template in plan.templates.values() {
        for hole in template.holes.values() {
            pending.push(hole.ty);
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element {
                    children, events, ..
                }
                | TemplateNode::Component {
                    children, events, ..
                } => {
                    for event in events.values() {
                        pending.push(event.argument_row_type);
                    }
                    nodes.extend(children);
                }
                TemplateNode::Guest { frame, events } => {
                    pending.extend(frame.bindings.iter().map(|b| b.ty));
                    pending.extend(events.values().map(|e| e.argument_row_type));
                }
                TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::Text { .. }
                | TemplateNode::Hole { .. }
                | TemplateNode::Region { .. }
                | TemplateNode::List { .. }
                | TemplateNode::Application { .. }
                | TemplateNode::MemberView { .. } => {}
            }
        }
    }
    for output in plan.interface.outputs.values() {
        pending.push(output.row_type);
        for field in output.fields.values() {
            pending.push(field.ty.ty);
        }
    }
    for query in plan.interface.queries.values() {
        pending.push(query.row_type);
        for param in &query.parameters {
            pending.push(param.ty);
        }
    }
    for verb in plan.interface.verbs.values() {
        pending.push(verb.argument_row_type);
        pending.push(verb.result);
    }
    for interface in plan
        .interface
        .provides
        .values()
        .chain(plan.interface.requires.values())
    {
        for fields in [&interface.inputs, &interface.outputs] {
            for field in fields.values() {
                pending.push(field.ty.ty);
            }
        }
        for query in interface.queries.values() {
            pending.push(query.row_type);
            for param in &query.parameters {
                pending.push(param.ty);
            }
        }
        for verb in interface.verbs.values() {
            pending.push(verb.argument_row_type);
            pending.push(verb.result);
        }
    }

    // Shared types may appear in many schemas or form cycles. The plan
    // verifier checks reference validity separately.
    let mut visited = vec![false; plan.types.len()];
    while let Some(id) = pending.pop() {
        let Some(seen) = visited.get_mut(id.0 as usize) else {
            continue;
        };
        if std::mem::replace(seen, true) {
            continue;
        }
        match &plan.types[id.0 as usize] {
            TypeDef::FunctionLocal { .. } => return Err(CodecError::FunctionLocalType(detail(id))),
            TypeDef::Record { fields } => {
                for field in fields.values() {
                    pending.push(field.ty);
                }
            }
            TypeDef::Row { fields } => {
                for field in fields.values() {
                    pending.push(field.ty);
                }
            }
            TypeDef::Union { cases } => {
                for &ty in cases.values() {
                    pending.push(ty);
                }
            }
            TypeDef::Array { element } | TypeDef::Set { element } => pending.push(*element),
            TypeDef::Optional { value } | TypeDef::Available { value } => pending.push(*value),
            TypeDef::Map { key, value } => {
                pending.push(*key);
                pending.push(*value);
            }
            TypeDef::Signature { parameters, result } => {
                pending.extend_from_slice(parameters);
                pending.push(*result);
            }
            TypeDef::Reference { kind } => match kind {
                RefKind::RowRef { row_type }
                | RefKind::FieldRef { row_type, .. }
                | RefKind::Writable { row_type, .. }
                | RefKind::Collection { row_type }
                | RefKind::Output { row_type } => pending.push(*row_type),
                RefKind::Query { signature } | RefKind::Verb { signature } => {
                    pending.push(*signature)
                }
                RefKind::PerRowRef { owner, .. } => pending.push(*owner),
                RefKind::Members { .. } | RefKind::PatternRef { .. } | RefKind::Instance { .. } => {
                }
            },
            TypeDef::Unit
            | TypeDef::Bool
            | TypeDef::Number
            | TypeDef::Int
            | TypeDef::Decimal { .. }
            | TypeDef::String
            | TypeDef::Bytes
            | TypeDef::Principal
            | TypeDef::Time
            | TypeDef::Date
            | TypeDef::Opaque
            | TypeDef::Blob
            | TypeDef::Enum { .. }
            | TypeDef::UnavailableReason
            | TypeDef::Vector { .. } => {}
        }
    }
    Ok(())
}

fn executable_reader(bytes: &[u8]) -> std::result::Result<Reader<'_>, DecodeError> {
    if bytes.len() > MAX_BYTES {
        return Err(DecodeError {
            rule: CodecError::LimitExceeded,
            offset: MAX_BYTES,
        });
    }
    if !bytes.starts_with(MAGIC) {
        return Err(DecodeError {
            rule: CodecError::InvalidMagic,
            offset: bytes.iter().zip(MAGIC).take_while(|(a, b)| a == b).count(),
        });
    }
    let mut reader = Reader {
        offset: MAGIC.len(),
        ..Reader::new(bytes)
    };
    reader
        .decode::<u32>()
        .and_then(check_format)
        .map_err(|rule| DecodeError {
            rule,
            offset: reader.position(),
        })?;
    reader.offset = MAGIC.len();
    Ok(reader)
}

fn check_format(version: u32) -> Result<()> {
    if version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(CodecError::UnsupportedFormat)
    }
}

#[derive(Default)]
struct Budget {
    depth: usize,
    entries: usize,
}

impl Budget {
    fn enter(&mut self) -> Result<()> {
        if self.depth == MAX_DEPTH {
            return Err(CodecError::LimitExceeded);
        }
        self.depth += 1;
        Ok(())
    }

    fn count(&mut self, count: usize) -> Result<()> {
        if count > MAX_COUNT || count > MAX_ENTRIES - self.entries {
            return Err(CodecError::LimitExceeded);
        }
        self.entries += count;
        Ok(())
    }
}

pub(super) struct Writer {
    bytes: Vec<u8>,
    budget: Budget,
}

impl Writer {
    fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_BYTES - self.bytes.len() {
            return Err(CodecError::LimitExceeded);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    pub(super) fn tag(&mut self, tag: u8) -> Result<()> {
        self.bytes(&[tag])
    }

    fn unsigned(&mut self, value: u64) -> Result<()> {
        integer::write_unsigned(value, |byte| self.tag(byte))
    }

    fn blob(&mut self, bytes: &[u8]) -> Result<()> {
        self.unsigned(bytes.len() as u64)?;
        self.bytes(bytes)
    }

    fn count(&mut self, count: usize) -> Result<()> {
        self.budget.count(count)?;
        self.unsigned(count as u64)
    }

    pub(super) fn nested<T>(&mut self, write: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.budget.enter()?;
        let result = write(self);
        self.budget.depth -= 1;
        result
    }

    fn ordered<'a, K: Wire + 'a, V>(
        &mut self,
        count: usize,
        entries: impl Iterator<Item = (&'a K, V)>,
        write_value: impl Fn(&mut Self, V) -> Result<()>,
    ) -> Result<()> {
        self.count(count)?;
        let mut sorted = Vec::with_capacity(count);
        let mut remaining = MAX_BYTES - self.bytes.len();
        for (key, value) in entries {
            let start = self.bytes.len();
            key.write(self)?;
            let size = self.bytes.len() - start;
            remaining = remaining
                .checked_sub(size)
                .ok_or(CodecError::LimitExceeded)?;
            sorted.push((self.bytes.split_off(start), value));
        }
        super::map::sort_entries(&mut sorted);
        let mut previous = None;
        for (key, value) in sorted {
            if previous.as_ref().is_some_and(|prior| prior >= &key) {
                return Err(CodecError::UnorderedKey);
            }
            self.bytes(&key)?;
            write_value(self, value)?;
            previous = Some(key);
        }
        Ok(())
    }
}

/// Budget for one source or destination expression.
#[derive(Clone, Copy)]
struct ExpressionBudget {
    remaining: usize,
    depth_left: usize,
}

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
    budget: Budget,
    flow_limits: Option<FlowCheckLimits>,
    expression: Option<ExpressionBudget>,
    #[cfg(target_arch = "wasm32")]
    error: Option<CodecError>,
}

// Keep the precise rule on the Wasm reader so each nested result only
// needs to signal failure. Only `decode` consumes it, at the same cursor.
#[cfg(target_arch = "wasm32")]
pub(super) struct Failure(());
#[cfg(not(target_arch = "wasm32"))]
pub(super) type Failure = CodecError;
pub(super) type Read<T> = std::result::Result<T, Failure>;

impl<'a> Reader<'a> {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn fail(&mut self, error: CodecError) -> Failure {
        self.error = Some(error);
        Failure(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn fail(&mut self, error: CodecError) -> Failure {
        error
    }

    fn decode<T: Wire>(&mut self) -> Result<T> {
        #[cfg(target_arch = "wasm32")]
        return T::read(self).map_err(|Failure(())| self.error.take().expect("wire error"));
        #[cfg(not(target_arch = "wasm32"))]
        T::read(self)
    }

    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offset: 0,
            budget: Budget::default(),
            flow_limits: None,
            expression: None,
            #[cfg(target_arch = "wasm32")]
            error: None,
        }
    }

    fn bytes(&mut self, count: usize) -> Read<&'a [u8]> {
        let tail = &self.bytes[self.offset..];
        let bytes = tail
            .get(..count)
            .ok_or_else(|| self.fail(CodecError::UnexpectedEnd))?;
        self.offset += count;
        Ok(bytes)
    }

    /// Reads the next tag without consuming bytes.
    pub(super) fn peek_tag(&self) -> Option<u8> {
        self.bytes.get(self.offset).copied()
    }

    pub(super) fn tag(&mut self) -> Read<u8> {
        self.byte().map_err(|e| self.fail(e))
    }

    fn byte(&mut self) -> Result<u8> {
        let Some(tag) = self.peek_tag() else {
            return Err(CodecError::UnexpectedEnd);
        };
        self.offset += 1;
        Ok(tag)
    }

    /// Reads only the prefix selected by the tag. Each nested operand
    /// consumes its own depth and entry budget through its wire reader.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn operands<T: Wire>(&mut self, values: &mut [T]) -> Read<()> {
        for value in values {
            *value = T::read(self)?;
        }
        Ok(())
    }

    fn unsigned(&mut self) -> Read<u64> {
        integer::read_unsigned(|| self.byte(), CodecError::InvalidInteger).map_err(|e| self.fail(e))
    }

    /// Returns a single Wasm register. The out-of-range sentinel leaves
    /// all 32 bits available to IDs and preserves the original decode rule.
    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn word(&mut self) -> u64 {
        match self.unsigned() {
            Ok(n) if n <= u64::from(u32::MAX) => n,
            Ok(_) => {
                self.fail(CodecError::InvalidInteger);
                u64::MAX
            }
            Err(Failure(())) => u64::MAX,
        }
    }

    fn size(&mut self, max: usize) -> Read<usize> {
        let value = self.unsigned()?;
        if value > max as u64 {
            return Err(self.fail(CodecError::LimitExceeded));
        }
        Ok(value as usize)
    }

    fn blob(&mut self) -> Read<&'a [u8]> {
        let size = self.size(MAX_BYTES)?;
        self.bytes(size)
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    fn count(&mut self) -> Read<usize> {
        #[cfg(target_arch = "wasm32")]
        return self.entry_count().map(|n| n.get() - 1).ok_or(Failure(()));
        #[cfg(not(target_arch = "wasm32"))]
        self.count_at_most(MAX_COUNT)
    }

    // MAX_COUNT leaves room to encode count + 1 in one Wasm register.
    // Zero signals the failure already recorded on the reader.
    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn entry_count(&mut self) -> Option<std::num::NonZeroUsize> {
        std::num::NonZeroUsize::new(self.count_at_most(MAX_COUNT).ok()? + 1)
    }

    fn count_at_most(&mut self, max: usize) -> Read<usize> {
        let count = self.size(max.min(MAX_COUNT))?;
        self.budget.count(count).map_err(|e| self.fail(e))?;
        Ok(count)
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    fn vec_entries<T: Wire>(&mut self, count: usize) -> Read<Vec<T>> {
        let mut entries = Vec::new();
        for _ in 0..count {
            entries.push(T::read(self)?);
        }
        Ok(entries)
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    fn map<K: Wire + Ord, V: Wire>(&mut self) -> Read<PlanMap<K, V>> {
        let count = self.count()?;
        let mut previous = None;
        let mut entries = Vec::new();
        for _ in 0..count {
            entries.push((self.key(&mut previous)?, V::read(self)?));
        }
        PlanMap::from_unique(entries).ok_or_else(|| self.fail(CodecError::UnorderedKey))
    }

    fn tree_map_at_most<K: Wire + Ord, V: Wire>(&mut self, max: usize) -> Read<BTreeMap<K, V>> {
        let count = self.count_at_most(max)?;
        let mut previous = None;
        let mut map = BTreeMap::new();
        for _ in 0..count {
            let key = self.key(&mut previous)?;
            if map.insert(key, V::read(self)?).is_some() {
                return Err(self.fail(CodecError::UnorderedKey));
            }
        }
        Ok(map)
    }

    pub(super) fn flow_policies(&mut self) -> Read<BTreeMap<PolicyId, PolicyDef>> {
        self.tree_map_at_most(
            self.flow_limits
                .map_or(MAX_COUNT, |limits| limits.max_policies),
        )
    }

    pub(super) fn flow_pairs(&mut self) -> Read<Vec<FlowPair>> {
        let max = self
            .flow_limits
            .map_or(MAX_COUNT, |limits| limits.max_pairs);
        let count = self.count_at_most(max)?;
        self.vec_entries(count)
    }

    /// Starts a separate budget for each side of a flow pair.
    pub(super) fn flow_expression(&mut self) -> Read<LabelExpr> {
        if let Some(limits) = self.flow_limits {
            let remaining = limits
                .max_expression_terms
                .checked_sub(1)
                .ok_or_else(|| self.fail(CodecError::LimitExceeded))?;
            self.expression = Some(ExpressionBudget {
                remaining,
                depth_left: limits.max_expression_depth,
            });
        }
        let result = LabelExpr::read(self);
        self.expression = None;
        result
    }

    /// Reserves a join's immediate children before decoding any of them.
    pub(super) fn label_terms(&mut self) -> Read<Vec<LabelExpr>> {
        let Some(budget) = self.expression else {
            return Vec::read(self);
        };
        let max = if budget.depth_left == 0 {
            0
        } else {
            budget.remaining
        };
        let count = self.count_at_most(max)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        self.expression = Some(ExpressionBudget {
            remaining: budget.remaining - count,
            depth_left: budget.depth_left - 1,
        });
        let terms = self.vec_entries(count);
        self.expression
            .as_mut()
            .expect("in a flow expression")
            .depth_left = budget.depth_left;
        terms
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    pub(super) fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        self.budget.enter().map_err(|e| self.fail(e))?;
        let result = read(self);
        self.budget.depth -= 1;
        result
    }

    fn key<K: Wire>(&mut self, previous: &mut Option<&'a [u8]>) -> Read<K> {
        let start = self.position();
        let key = K::read(self)?;
        self.check_key(previous, start)?;
        Ok(key)
    }

    /// Compares the original byte ranges in one place for every key type.
    #[inline(never)]
    fn check_key(&mut self, previous: &mut Option<&'a [u8]>, start: usize) -> Read<()> {
        let key = &self.bytes[start..self.position()];
        if previous.replace(key).is_some_and(|prior| prior >= key) {
            return Err(self.fail(CodecError::UnorderedKey));
        }
        Ok(())
    }

    fn position(&self) -> usize {
        self.offset
    }

    fn finish(&self) -> Result<()> {
        if self.position() == self.bytes.len() {
            Ok(())
        } else {
            Err(CodecError::TrailingBytes)
        }
    }
}

pub(super) trait Wire: Sized {
    fn write(&self, writer: &mut Writer) -> Result<()>;
    fn read(reader: &mut Reader<'_>) -> Read<Self>;
}

impl Wire for u64 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.unsigned(*self)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        reader.unsigned()
    }
}

impl Wire for u32 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        u64::from(*self).write(writer)
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        #[cfg(target_arch = "wasm32")]
        return Self::try_from(reader.word()).map_err(|_| Failure(()));
        #[cfg(not(target_arch = "wasm32"))]
        Self::try_from(u64::read(reader)?).map_err(|_| reader.fail(CodecError::InvalidInteger))
    }
}

impl Wire for i64 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        integer::zigzag_encode(*self).write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Ok(integer::zigzag_decode(u64::read(reader)?))
    }
}

impl Wire for bool {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.tag(u8::from(*self))
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        match reader.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            tag => Err(reader.fail(CodecError::UnknownTag(detail(tag)))),
        }
    }
}

impl<const N: usize> Wire for [u8; N] {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.bytes(self)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Ok(reader.bytes(N)?.try_into().expect("read the array width"))
    }
}

impl Wire for Text {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(self.index_key())
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Self::from_index_key(reader.blob()?).map_err(|_| reader.fail(CodecError::InvalidText))
    }
}

impl Wire for String {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(self.as_bytes())
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        let text = std::str::from_utf8(reader.blob()?)
            .map_err(|_| reader.fail(CodecError::InvalidText))?;
        Ok(text.to_owned())
    }
}

impl<T: Wire> Wire for Option<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.tag(u8::from(self.is_some()))?;
        if let Some(value) = self {
            value.write(writer)?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        match reader.tag()? {
            0 => Ok(None),
            1 => Ok(Some(T::read(reader)?)),
            tag => Err(reader.fail(CodecError::UnknownTag(detail(tag)))),
        }
    }
}

impl<T: Wire> Wire for Box<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        (**self).write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Ok(Box::new(T::read(reader)?))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.len())?;
        for value in self {
            value.write(writer)?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        let count = reader.count()?;
        reader.vec_entries(count)
    }
}

impl<T: Wire + Ord> Wire for BTreeSet<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter().map(|key| (key, ())), |_, ()| Ok(()))
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        let mut previous = None;
        let mut set = Self::new();
        for _ in 0..reader.count()? {
            if !set.insert(reader.key(&mut previous)?) {
                return Err(reader.fail(CodecError::UnorderedKey));
            }
        }
        Ok(set)
    }
}

impl<K: Wire + Ord> Wire for PlanSet<K> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter().map(|key| (key, ())), |_, ()| Ok(()))
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        let count = reader.count()?;
        let mut previous = None;
        let mut entries = Vec::new();
        for _ in 0..count {
            entries.push((reader.key(&mut previous)?, ()));
        }
        PlanSet::from_unique(entries).ok_or_else(|| reader.fail(CodecError::UnorderedKey))
    }
}

impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter(), |writer, value| value.write(writer))
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        reader.tree_map_at_most(MAX_COUNT)
    }
}

impl<K: Wire + Ord, V: Wire> Wire for PlanMap<K, V> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter(), |writer, value| value.write(writer))
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        reader.map()
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Bytes(pub Vec<u8>);

impl Wire for Bytes {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(&self.0)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Ok(Self(reader.blob()?.to_vec()))
    }
}

/// Binary64 bits with one NaN and distinct encodings for the two zeros.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Number(u64);

impl Number {
    /// Constructs a plan number, using the canonical representative of NaN.
    pub fn new(value: f64) -> Self {
        Self(crate::canonical_number_bits(value))
    }

    pub fn bits(self) -> u64 {
        self.0
    }
}

impl Wire for Number {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        self.0.to_be_bytes().write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        let bits = u64::from_be_bytes(Wire::read(reader)?);
        let number = Self::new(f64::from_bits(bits));
        if number.bits() != bits {
            return Err(reader.fail(CodecError::InvalidFloat));
        }
        Ok(number)
    }
}

/// Finite binary32 vector component.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Component(u32);

impl Component {
    pub fn new(value: f32) -> Result<Self> {
        if value.is_finite() {
            Ok(Self(value.to_bits()))
        } else {
            Err(CodecError::InvalidFloat)
        }
    }

    pub fn bits(self) -> u32 {
        self.0
    }
}

impl Wire for Component {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        self.0.to_be_bytes().write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Read<Self> {
        Self::new(f32::from_be_bytes(Wire::read(reader)?)).map_err(|e| reader.fail(e))
    }
}

// RULING-PENDING(LABEL-97). The wire frame is a `COSE_Sign1` that carries the
// payload, and then the signer's key. The prefix separates the payload from
// gestures.
const SUCCESSION_DOMAIN: &[u8] = b"cf-succession-v2\n";
// The purpose of the earlier version, whose frame opened with it and held no
// `COSE_Sign1`.
const EARLIER_SUCCESSION_DOMAIN: &[u8] = b"cf-succession\n";

impl super::Succession {
    /// Returns what a principal signs and a verifier checks: the
    /// `Sig_structure` of the `COSE_Sign1` whose payload is
    /// [`Self::signing_bytes`].
    pub fn to_be_signed(&self) -> Result<Vec<u8>> {
        Ok(commonfabric_core_cose::to_be_signed(&self.signing_bytes()?))
    }

    /// Returns the domain-separated payload of the statement's `COSE_Sign1`.
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        let mut writer = Writer {
            bytes: SUCCESSION_DOMAIN.to_vec(),
            budget: Budget::default(),
        };
        self.write(&mut writer)?;
        Ok(writer.bytes)
    }

    /// Signs with the host's key for `signer`.
    pub fn sign(
        self,
        sign: impl FnOnce(&[u8]) -> (super::SuccessionSignature, super::SuccessionKey),
    ) -> Result<super::SuccessionStatement> {
        let (signature, key) = sign(&self.to_be_signed()?);
        Ok(super::SuccessionStatement {
            claim: self,
            signature,
            key,
        })
    }
}

// RULING-PENDING(LABEL-97).
impl super::SuccessionStatement {
    /// Encodes a single statement for storage or transport.
    pub fn encode(&self) -> Result<Vec<u8>> {
        Ok(commonfabric_core_cose::SignedRecord {
            statement: &self.claim.signing_bytes()?,
            signature: &self.signature,
            key: &self.key,
        }
        .encode())
    }

    /// Whether `bytes` open as the earlier version of a statement does.
    /// `decode` refuses one, and a host that reads stored statements uses
    /// this to say why.
    pub fn is_earlier_version(bytes: &[u8]) -> bool {
        bytes.starts_with(EARLIER_SUCCESSION_DOMAIN)
    }

    /// Reads exactly one canonical statement, leaving authentication to the kernel.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (payload, signature, rest) =
            commonfabric_core_cose::read_sign1_with(bytes).ok_or(CodecError::InvalidMagic)?;
        if rest.len() > commonfabric_core_cose::KEY_ITEM_BYTES {
            return Err(CodecError::TrailingBytes);
        }
        let key = commonfabric_core_cose::read_key(rest).ok_or(CodecError::UnexpectedEnd)?;
        let body = payload
            .strip_prefix(SUCCESSION_DOMAIN)
            .ok_or(CodecError::InvalidMagic)?;
        let mut reader = Reader::new(body);
        let claim = reader.decode::<super::Succession>()?;
        reader.finish()?;
        Ok(Self {
            claim,
            signature: *signature,
            key: *key,
        })
    }
}

#[test]
fn compact_tables_keep_wire_order_when_varint_order_differs_from_id_order() {
    use super::FieldId;

    fn encode(table: &impl Wire) -> Vec<u8> {
        let mut writer = Writer {
            bytes: Vec::new(),
            budget: Budget::default(),
        };
        table.write(&mut writer).unwrap();
        writer.bytes
    }

    let keys = [FieldId(255), FieldId(256), FieldId(0), FieldId(u32::MAX)];
    let pairs = keys.map(|key| (key, key.0));
    let map = PlanMap::from(pairs);
    let set = PlanSet::from(keys);
    let map_bytes = encode(&map);
    let set_bytes = encode(&set);
    assert_eq!(map_bytes, encode(&BTreeMap::from(pairs)));
    assert_eq!(set_bytes, encode(&BTreeSet::from(keys)));
    assert_eq!(Reader::new(&map_bytes).decode::<PlanMap<_, _>>(), Ok(map));
    assert_eq!(Reader::new(&set_bytes).decode::<PlanSet<_>>(), Ok(set));
    for bytes in [[2, 1, 1], [2, 2, 1]] {
        assert_eq!(
            Reader::new(&bytes).decode::<PlanSet<FieldId>>(),
            Err(CodecError::UnorderedKey)
        );
    }
    for bytes in [[2, 1, 0, 1, 1], [2, 2, 0, 1, 1]] {
        assert_eq!(
            Reader::new(&bytes).decode::<PlanMap<FieldId, u32>>(),
            Err(CodecError::UnorderedKey)
        );
    }
}

#[cfg(test)]
fn check_grouped_operation(bytes: &[u8], op: super::Operation) {
    use super::Operation;

    let mut writer = Writer {
        bytes: Vec::new(),
        budget: Budget::default(),
    };
    op.write(&mut writer).unwrap();
    assert_eq!(writer.bytes, bytes);
    let mut reader = Reader::new(bytes);
    assert_eq!(reader.decode::<Operation>(), Ok(op));
    assert_eq!(reader.finish(), Ok(()));
    for end in 0..bytes.len() {
        let mut reader = Reader::new(&bytes[..end]);
        assert_eq!(reader.decode::<Operation>(), Err(CodecError::UnexpectedEnd));
        assert_eq!(reader.position(), end);
        assert_eq!(reader.budget.depth, 0);
    }
}

#[test]
fn grouped_ids_keep_their_namespaces_and_error_offsets() {
    use super::{InterfaceId, Operation, ValueId, VerbId};

    let bytes = [66, 0, 128, 1, 255, 1, 255, 255, 255, 255, 15];
    let op = Operation::SendMember {
        member: ValueId(0),
        interface: InterfaceId(128),
        verb: VerbId(255),
        event: ValueId(u32::MAX),
    };
    check_grouped_operation(&bytes, op);
}

#[test]
fn grouped_operands_stop_at_the_variant_boundary() {
    use super::{JoinKind, NodeId, Operation, QueryEdge, SiteId, ValueId};

    // Three variable-width IDs precede the count and elements of the insert.
    let bytes = [84, 0, 128, 1, 255, 1, 2, 3, 4];
    let op = Operation::ArraySplice {
        array: ValueId(0),
        start: ValueId(128),
        delete: ValueId(255),
        insert: vec![ValueId(3), ValueId(4)],
    };
    check_grouped_operation(&bytes, op);
    let mut reader = Reader::new(&[2, 1, 128, 0, 3]);
    assert_eq!(
        reader.decode::<Operation>(),
        Err(CodecError::InvalidInteger)
    );
    assert_eq!(reader.position(), 4);

    let mut bytes = vec![5, 1, 2, 3, 4, 0, 0];
    bytes.extend([8; 32]);
    let mut reader = Reader::new(&bytes);
    assert_eq!(
        reader.decode::<Operator>(),
        Ok(Operator::Join {
            left: QueryEdge {
                node: NodeId(1),
                row_type: TypeId(2)
            },
            right: QueryEdge {
                node: NodeId(3),
                row_type: TypeId(4)
            },
            on: Vec::new(),
            kind: JoinKind::Inner,
            site: SiteId([8; 32]),
        })
    );
    reader.finish().unwrap();
    reader = Reader::new(&bytes);
    reader.budget.depth = MAX_DEPTH - 1;
    assert_eq!(reader.decode::<Operator>(), Err(CodecError::LimitExceeded));
    assert_eq!(reader.position(), 1);
    assert_eq!(reader.budget.depth, MAX_DEPTH - 1);
}

/// Commits the export to its exact lowered body, function slot and module.
pub fn transformation_binding(
    plan: &ExecutablePlan,
    id: super::FunctionId,
    module: &[u8; 32],
    symbol: &Text,
) -> Result<[u8; 32]> {
    let mut writer = Writer {
        bytes: b"CRTF\x01".to_vec(),
        budget: Budget::default(),
    };
    module.write(&mut writer)?;
    symbol.write(&mut writer)?;
    id.write(&mut writer)?;
    plan.functions
        .get(id.0 as usize)
        .ok_or(CodecError::InvalidInteger)?
        .write(&mut writer)?;
    Ok(digest(&writer.bytes).0)
}
