//! FOLLOW-31 through FOLLOW-35. A reach item is a projection of the IR,
//! encoded with the plan codec so policy atoms, labels and text have the
//! same canonical representation as the plan. Projections are data only.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;

/// Permanent declaration keys. Sender access is independent of verb identity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Capability {
    Sink(EffectId),
    Input(InputId),
    Verb(VerbId),
    Sender(HandlerId),
    Output(ViewId),
    Query(ExportQueryId),
    Rule(RuleId),
    Floors(RelationId),
    Policy(PolicyId),
    Labels,
    Handler(HandlerId),
    Owner(HandlerId),
}

impl Capability {
    fn wire(self) -> (u8, u32) {
        match self {
            Self::Sink(id) => (0, id.0),
            Self::Input(id) => (1, id.0),
            Self::Verb(id) => (2, id.0),
            Self::Sender(id) => (3, id.0),
            Self::Output(id) => (4, id.0),
            Self::Query(id) => (5, id.0),
            Self::Rule(id) => (6, id.0),
            Self::Floors(id) => (7, id.0),
            Self::Policy(id) => (8, id.0),
            Self::Labels => (9, 0),
            Self::Handler(id) => (10, id.0),
            Self::Owner(id) => (11, id.0),
        }
    }
}

/// Each value decodes with `decode_executable` for inspection. References
/// such as type IDs resolve against the corresponding full plan.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Reach(pub BTreeMap<Capability, Vec<u8>>);

/// The old and new declarations let an inspector show changes within a sink.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Difference {
    pub added: Reach,
    pub removed: Reach,
    pub changed: BTreeMap<Capability, (Vec<u8>, Vec<u8>)>,
}

fn item(out: &mut Vec<u8>, key: Capability, value: &[u8]) {
    let (kind, id) = key.wire();
    out.push(kind);
    out.extend(id.to_le_bytes());
    blob(out, value);
}

fn blob(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend(bytes);
}

impl Reach {
    /// Returns a stable sequence of tagged IDs and framed IR declarations.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = b"cf-row/reach\x01".to_vec();
        for (&key, value) in &self.0 {
            item(&mut out, key, value);
        }
        out
    }

    /// Reports changes without influencing upgrade admission (D40).
    pub fn difference(&self, next: &Self) -> Difference {
        let mut delta = Difference::default();
        for (&key, before) in &self.0 {
            match next.0.get(&key) {
                None => {
                    delta.removed.0.insert(key, before.clone());
                }
                Some(after) if before != after => {
                    delta.changed.insert(key, (before.clone(), after.clone()));
                }
                _ => {}
            }
        }
        for (&key, after) in &next.0 {
            if !self.0.contains_key(&key) {
                delta.added.0.insert(key, after.clone());
            }
        }
        delta
    }
}

impl Difference {
    /// Frames additions and removals, then ordered pairs of changed items.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = b"cf-row/reach-diff\x01".to_vec();
        blob(&mut out, &self.added.encode());
        blob(&mut out, &self.removed.encode());
        for (&key, (before, after)) in &self.changed {
            item(&mut out, key, before);
            blob(&mut out, after);
        }
        out
    }
}

fn empty(header: &Header) -> ExecutablePlan {
    ExecutablePlan {
        header: header.clone(),
        types: vec![],
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    }
}

/// Projects verified summaries, including request reads and the request
/// record's field set. The body of a function is outside the reach comparison.
pub fn reach(plan: &ExecutablePlan) -> Result<Reach, CodecError> {
    let mut result = Reach::default();
    let mut add = |key, declaration: ExecutablePlan| -> Result<(), CodecError> {
        result.0.insert(key, encode_executable(&declaration)?);
        Ok(())
    };
    let projection = || empty(&plan.header);
    for (&id, sink) in &plan.effects {
        let mut entry = projection();
        entry.effects.insert(id, sink.clone());
        if let Some(request) = plan.functions.get(sink.request.0 as usize) {
            if let Some(TypeDef::Signature { result, .. }) =
                plan.types.get(request.signature.0 as usize)
                && let Some(ty) = plan.types.get(result.0 as usize)
            {
                entry.types.push(ty.clone());
            }
            entry.functions.push(Function {
                body: Block {
                    parameters: vec![],
                    result: None,
                    instructions: vec![],
                    exit: Exit::Return { value: None },
                },
                locals: vec![],
                calls: Default::default(),
                signature: request.signature,
                kind: request.kind.clone(),
                effects: request.effects.clone(),
                result_label: request.result_label.clone(),
            });
        }
        add(Capability::Sink(id), entry)?;
    }
    for (&id, input) in &plan.inputs {
        let mut entry = projection();
        entry.inputs.insert(id, input.clone());
        add(Capability::Input(id), entry)?;
    }
    // Enqueue sites may construct their own request. The handler
    // summary bounds the fields in scope there, including reads through
    // bound parameters. Keep it once even if it reaches many sinks.
    for (&id, handler) in &plan.handlers {
        let mut entry = projection();
        entry.handlers.insert(id, handler.clone());
        if let Some(reads) = plan.interface.collection_reads.get(&id) {
            entry.interface.collection_reads.insert(id, reads.clone());
        }
        add(Capability::Handler(id), entry)?;
    }
    for (&id, verb) in &plan.interface.verbs {
        let mut entry = projection();
        entry.interface.verbs.insert(id, verb.clone());
        add(Capability::Verb(id), entry)?;
    }
    for &id in &plan.interface.owner_handlers {
        let mut entry = projection();
        entry.interface.owner_handlers.insert(id);
        add(Capability::Owner(id), entry)?;
    }
    for &id in &plan.interface.sender_handlers {
        let mut entry = projection();
        entry.interface.sender_handlers.insert(id);
        add(Capability::Sender(id), entry)?;
    }
    for (&id, output) in &plan.interface.outputs {
        let mut entry = projection();
        entry.interface.outputs.insert(id, output.clone());
        if let Some(view) = plan.views.get(&id) {
            entry.views.insert(id, view.clone());
        }
        add(Capability::Output(id), entry)?;
    }
    for (&id, query) in &plan.interface.queries {
        let mut entry = projection();
        entry.interface.queries.insert(id, query.clone());
        add(Capability::Query(id), entry)?;
    }
    for (&id, rule) in &plan.rules {
        let mut entry = projection();
        entry.rules.insert(id, rule.clone());
        if let Some(query) = plan.queries.get(&rule.query) {
            let mut trigger = query.clone();
            trigger.nodes.clear();
            trigger.guards.clear();
            entry.queries.insert(rule.query, trigger);
        }
        add(Capability::Rule(id), entry)?;
    }
    for (&id, relation) in &plan.relations {
        let mut floors = relation.clone();
        floors.indexes.clear();
        floors.fields.retain(|_, f| {
            f.floor.is_some() || f.write_ceiling.is_some() || f.ty.requires_integrity.is_some()
        });
        if !floors.fields.is_empty() || floors.policies != RelationPolicies::default() {
            let mut entry = projection();
            entry.relations.insert(id, floors);
            add(Capability::Floors(id), entry)?;
        }
    }
    for (&id, policy) in &plan.policies {
        let mut entry = projection();
        entry.policies.insert(id, policy.clone());
        add(Capability::Policy(id), entry)?;
    }
    if !plan.labels.is_empty() {
        let mut entry = projection();
        entry.labels.clone_from(&plan.labels);
        add(Capability::Labels, entry)?;
    }
    Ok(result)
}

/// A signed record stores opaque blobs. Read frames by borrowing their
/// actual bytes before allocating, and reject duplicate or unordered IDs.
fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = bytes.split_first_chunk()?;
    *bytes = tail;
    Some(*head)
}

fn read_blob<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let size = usize::try_from(u64::from_le_bytes(take(bytes)?)).ok()?;
    let (value, tail) = bytes.split_at_checked(size)?;
    *bytes = tail;
    Some(value)
}

fn read_item(bytes: &mut &[u8]) -> Option<(Capability, Vec<u8>)> {
    let [kind] = take(bytes)?;
    let id = u32::from_le_bytes(take(bytes)?);
    let key = match kind {
        0 => Capability::Sink(EffectId(id)),
        1 => Capability::Input(InputId(id)),
        2 => Capability::Verb(VerbId(id)),
        3 => Capability::Sender(HandlerId(id)),
        4 => Capability::Output(ViewId(id)),
        5 => Capability::Query(ExportQueryId(id)),
        6 => Capability::Rule(RuleId(id)),
        7 => Capability::Floors(RelationId(id)),
        8 => Capability::Policy(PolicyId(id)),
        9 if id == 0 => Capability::Labels,
        10 => Capability::Handler(HandlerId(id)),
        11 => Capability::Owner(HandlerId(id)),
        _ => return None,
    };
    let value = read_blob(bytes)?;
    decode_executable(value).ok()?;
    Some((key, value.to_vec()))
}

impl Reach {
    /// Reads the ordered declarations in an upgrade record for display.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut input = bytes.strip_prefix(b"cf-row/reach\x01")?;
        let mut entries = BTreeMap::new();
        while !input.is_empty() {
            let (key, value) = read_item(&mut input)?;
            if entries
                .last_key_value()
                .is_some_and(|(&last, _)| last >= key)
            {
                return None;
            }
            entries.insert(key, value);
        }
        Some(Self(entries))
    }
}

impl Difference {
    /// Reads a signed difference. A key belongs to exactly one change set.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut input = bytes.strip_prefix(b"cf-row/reach-diff\x01")?;
        let added = Reach::decode(read_blob(&mut input)?)?;
        let removed = Reach::decode(read_blob(&mut input)?)?;
        if added.0.keys().any(|k| removed.0.contains_key(k)) {
            return None;
        }
        let mut changed = BTreeMap::new();
        while !input.is_empty() {
            let (key, before) = read_item(&mut input)?;
            let after = read_blob(&mut input)?;
            if added.0.contains_key(&key)
                || removed.0.contains_key(&key)
                || before == after
                || changed
                    .last_key_value()
                    .is_some_and(|(&last, _)| last >= key)
            {
                return None;
            }
            decode_executable(after).ok()?;
            changed.insert(key, (before, after.to_vec()));
        }
        Some(Self {
            added,
            removed,
            changed,
        })
    }
}
