//! Policy declarations and label derivations supplied to the core.

use super::*;

/// Portable IDs for declared policy atoms.
pub mod atom_kind {
    pub const USER: u32 = 0;
    pub const SERVICE: u32 = 1;
    pub const DISPLAYABLE_TO_USER: u32 = 2;
    pub const EXPIRES: u32 = 3;
    pub const TTL: u32 = 4;

    /// An authorized writer whose `Int` parameter is the locked `HandlerId`.
    pub const HANDLER: u32 = 5;
    pub const AUTHORED_BY: u32 = 6;
    pub const REPRESENTS_PRINCIPAL: u32 = 7;

    // Each write condition occupies its own mandatory clause. Only handler
    // clauses admit alternatives.
    pub const OWNER_PRINCIPAL: u32 = 8;
    pub const UI_ACTION: u32 = 9;
    pub const ADD_INTEGRITY: u32 = 10;
    pub const MODULE_POLICY: u32 = 11;
    /// One writer alternative binds a handler to its complete UI contract.
    pub const REVIEWED_HANDLER: u32 = 12;
    /// A principal wrote it, or a delegate did for them.
    pub const AUTHORED_FOR: u32 = 13;
    pub const CAVEAT: u32 = 14;
    pub const POLICY_CERTIFIED: u32 = 0x8000_0000;
}

record! {
    PolicyDef {
        confidentiality: Confidentiality,
        integrity: IntegrityExpr,
        authorship: Option<PolicyAtom>,
        represented_principal: Option<PolicyAtom>,
        authorized_writers: Option<Confidentiality>,
    }
}

/// A reviewed action names the shell surface and its ordered attestations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiContract {
    pub action: String,
    pub trusted_pattern: String,
    pub required_event_integrity: Vec<String>,
}

record! {
    /// A control whose press leaves evidence, with the handler that it sends to.
    #[derive(Ord, PartialOrd)]
    CommandControl {
        handler: HandlerId,
        action: Text,
        surface: Text,
        integrity: Vec<Text>,
    }
}

impl CommandControl {
    pub fn new(handler: HandlerId, contract: &UiContract) -> Self {
        let integrity = contract.required_event_integrity.iter();
        Self {
            handler,
            action: contract.action.as_str().into(),
            surface: contract.trusted_pattern.as_str().into(),
            integrity: integrity.map(|name| name.as_str().into()).collect(),
        }
    }
}

impl PolicyDef {
    pub fn has_write_conditions(&self) -> bool {
        [
            atom_kind::OWNER_PRINCIPAL,
            atom_kind::UI_ACTION,
            atom_kind::ADD_INTEGRITY,
        ]
        .into_iter()
        .any(|kind| self.condition(kind).is_some())
    }

    /// Reports whether a session without a server can enforce this policy. It
    /// can establish no authority, attestation or module policy.
    pub fn session_local(&self) -> bool {
        self.integrity == IntegrityExpr::None
            && self.authorship.is_none()
            && self.represented_principal.is_none()
            && self.authorized_writers.is_none()
            && self.confidentiality.clauses.iter().all(|clause| {
                clause
                    .alternatives
                    .iter()
                    .all(|atom| atom.kind != atom_kind::MODULE_POLICY)
            })
    }

    /// A scalar pair binds one mandatory plain handler. Alternatives and
    /// conjunctions of different writer clauses have no such binding.
    pub fn sole_handler(&self) -> Option<HandlerId> {
        let mut writers = self
            .authorized_writers
            .as_ref()?
            .clauses
            .iter()
            .filter(|c| {
                c.alternatives
                    .iter()
                    .any(|a| matches!(a.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER))
            });
        let clause = writers.next()?;
        if writers.next().is_some() || clause.alternatives.len() != 1 {
            return None;
        }
        let (id, contract) = clause.alternatives.first()?.writer()?;
        contract.is_none().then_some(id)
    }

    /// The controls whose presses this policy names for a write. Each can be a
    /// condition of its own or belong to one of the writers.
    pub fn actions(&self) -> impl Iterator<Item = UiContract> {
        let clauses = self.authorized_writers.iter().flat_map(|c| &c.clauses);
        let atoms = clauses.flat_map(|clause| &clause.alternatives);
        atoms.filter_map(|atom| atom.ui_contract().or_else(|| atom.writer()?.1))
    }

    /// Returns a mandatory write condition independently of handler alternatives.
    pub fn condition(&self, kind: u32) -> Option<&PolicyAtom> {
        self.authorized_writers
            .as_ref()?
            .clauses
            .iter()
            .flat_map(|clause| &clause.alternatives)
            .find(|atom| atom.kind == kind)
    }
}

impl PolicyAtom {
    /// The concept URI and the reference of its source entry.
    pub fn caveat(&self) -> Option<(&str, [u8; 32])> {
        if self.kind != atom_kind::CAVEAT || !self.guards.is_empty() || !self.evidence.is_empty() {
            return None;
        }
        let [
            AtomParameter::Text { value },
            AtomParameter::Digest { bytes },
        ] = self.parameters.as_slice()
        else {
            return None;
        };
        Some((std::str::from_utf8(value.index_key()).ok()?, *bytes))
    }

    /// Whether evidence that meets this requirement also meets `required`.
    /// Requiring that a principal wrote a value is
    /// stricter than also accepting what a delegate wrote for them.
    pub fn implies(&self, required: &Self) -> bool {
        self == required
            || self.kind == atom_kind::AUTHORED_BY
                && required.kind == atom_kind::AUTHORED_FOR
                && self.parameters == required.parameters
                && self.guards == required.guards
                && self.evidence == required.evidence
    }

    /// Decodes the exact UiAction parameter schema, including tuple order.
    pub fn ui_contract(&self) -> Option<UiContract> {
        if self.kind != atom_kind::UI_ACTION || !self.guards.is_empty() || !self.evidence.is_empty()
        {
            return None;
        }
        let parameters = if self.paired_handler().is_some() {
            &self.parameters[..3]
        } else {
            self.parameters.as_slice()
        };
        UiContract::decode(parameters)
    }

    /// Scalar pairs name their writer after the contract. A three-parameter
    /// condition is independent, including on a stored predecessor.
    pub fn paired_handler(&self) -> Option<HandlerId> {
        match self.parameters.as_slice() {
            [_, _, _, AtomParameter::Int { value }] if self.kind == atom_kind::UI_ACTION => {
                Some(HandlerId(u32::try_from(*value).ok()?))
            }
            _ => None,
        }
    }

    /// Reports whether this condition applies to the handler. A condition
    /// without a paired handler applies to every writer.
    pub fn binds(&self, handler: HandlerId) -> bool {
        self.paired_handler().is_none_or(|id| id == handler)
    }

    /// Keeps the contract with its own writer in an alternative (LANG-121).
    pub fn writer(&self) -> Option<(HandlerId, Option<UiContract>)> {
        if !self.guards.is_empty() || !self.evidence.is_empty() {
            return None;
        }
        let [AtomParameter::Int { value }, rest @ ..] = self.parameters.as_slice() else {
            return None;
        };
        let handler = HandlerId(u32::try_from(*value).ok()?);
        match self.kind {
            atom_kind::HANDLER if rest.is_empty() => Some((handler, None)),
            atom_kind::REVIEWED_HANDLER => Some((handler, Some(UiContract::decode(rest)?))),
            _ => None,
        }
    }
}

impl UiContract {
    fn decode(parameters: &[AtomParameter]) -> Option<Self> {
        let [action, pattern, integrity] = parameters else {
            return None;
        };
        Some(UiContract {
            action: action.nonempty_text()?,
            trusted_pattern: pattern.nonempty_text()?,
            required_event_integrity: integrity.certifications()?,
        })
    }
}

impl AtomParameter {
    pub fn nonempty_text(&self) -> Option<String> {
        let Self::Text { value } = self else {
            return None;
        };
        let s = String::from_utf16(&value.to_utf16()).ok()?;
        (!s.trim().is_empty()).then_some(s)
    }

    /// Encodes a parameterized atom inside an ordered evidence tuple.
    pub fn certified(policy: Self) -> Self {
        Self::Tuple {
            values: vec![
                Self::Int {
                    value: i64::from(atom_kind::POLICY_CERTIFIED),
                },
                policy,
            ],
        }
    }

    /// Each element denotes a PolicyCertified witness with a literal policy ID.
    pub fn certifications(&self) -> Option<Vec<String>> {
        let Self::Tuple { values } = self else {
            return None;
        };
        if values.is_empty() {
            return None;
        }
        values
            .iter()
            .map(|entry| {
                let Self::Tuple { values } = entry else {
                    return None;
                };
                match values.as_slice() {
                    [Self::Int { value }, policy]
                        if *value == i64::from(atom_kind::POLICY_CERTIFIED) =>
                    {
                        policy.nonempty_text()
                    }
                    _ => None,
                }
            })
            .collect()
    }
}

record! {
    /// A conjunction of clauses, each containing alternative atoms.
    Confidentiality {
        clauses: PlanKeys<PolicyClause>,
    }
}

impl Confidentiality {
    /// Reports whether one of the readers is the acting person.
    pub fn names_actor(&self) -> bool {
        self.clauses.iter().any(PolicyClause::names_actor)
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    PolicyClause {
        alternatives: PlanKeys<PolicyAtom>,
    }
}

impl PolicyClause {
    /// Reports whether one of the readers is the acting person.
    pub fn names_actor(&self) -> bool {
        self.alternatives.iter().any(|atom| {
            matches!(
                atom.parameters.as_slice(),
                [AtomParameter::Context {
                    value: ContextValue::Principal
                }]
            )
        })
    }
}

record! {
    /// A registry atom and its typed, positional parameters.
    #[derive(Ord, PartialOrd)]
    PolicyAtom {
        kind: u32,
        parameters: Vec<AtomParameter>,
        guards: PlanTable<u32, AtomParameter>,
        evidence: PlanTable<u32, EvidenceBinding>,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    AtomParameter {
        0 => Bool { value: bool },
        1 => Int { value: i64 },
        2 => Text { value: Text },
        3 => Principal { value: Text },
        4 => Time { ticks: i64 },
        5 => Digest { bytes: [u8; 32] },
        6 => Field { field: FieldUse },
        7 => Input { input: InputId },
        8 => Parameter { parameter: ParameterId },
        9 => Context { value: ContextValue },
        10 => Tuple { values: Vec<AtomParameter> },
        11 => Policy { policy: PolicyId },
        12 => Bytes { bytes: Bytes },
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    EvidenceBinding {
        evidence_kind: u32,
        bindings: PlanTable<u32, AtomParameter>,
    }
}

tagged! {
    IntegrityExpr {
        0 => None,
        1 => Atom { atom: PolicyAtom },
        2 => All { terms: Vec<IntegrityExpr> },
        3 => Any { terms: Vec<IntegrityExpr> },
    }
}

record! {
    #[derive(Default)]
    RelationPolicies {
        existence: Option<PolicyId>,
        declared_floor: Option<PolicyId>,
        write_ceiling: Option<PolicyId>,
        authorship: Option<PolicyId>,
        represented_principal: Option<PolicyId>,
        authorized_writers: Option<PolicyId>,
    }
}

tagged! {
    LabelExpr {
        0 => Declared { policy: PolicyId },
        1 => Param { parameter: ParameterId },
        2 => Field { field: FieldUse },
        3 => Existence { relation: RelationId },
        4 => Context { value: ContextValue },
        5 => Join { terms: Vec<LabelExpr> => label_terms },
        6 => Dynamic,
    }
}

record! {
    /// The canonical policies section followed by the pairs to check under CORE-99.
    FlowCheck {
        policies: std::collections::BTreeMap<PolicyId, PolicyDef> => flow_policies,
        pairs: Vec<FlowPair> => flow_pairs,
    }
}

record! {
    FlowPair {
        source: LabelExpr => flow_expression,
        destination: LabelExpr => flow_expression,
    }
}

tagged! {
    #[derive(Ord, PartialOrd)]
    LabelTarget {
        0 => OperatorColumn { [query: QueryId, node: NodeId, field: FieldId] },
        1 => ElementExistence { [query: QueryId, node: NodeId] },
        2 => ElementOrder { [query: QueryId, node: NodeId] },
        3 => TemplateExistence { [template: TemplateId, node: u32] },
        4 => FunctionResult { [function: FunctionId] },
        5 => EffectRequest { [effect: EffectId] },
        6 => SinkValue { site: InstructionSite },
        7 => SinkDestination { site: InstructionSite },
        8 => SinkBranch { site: InstructionSite },
    } operands([0u32; 3])
}

impl ExecutablePlan {
    /// Lists the policy on each field that a handler writes, directly or
    /// through a writable parameter. Many fields can name one policy.
    pub fn write_ceilings(&self, handler: HandlerId) -> impl Iterator<Item = PolicyId> {
        self.handlers.get(&handler).into_iter().flat_map(move |h| {
            let direct = h.effects.writes.iter().filter_map(|field| {
                self.relations
                    .get(&field.relation)?
                    .fields
                    .get(&field.field)?
                    .write_ceiling
            });
            let through =
                h.effects
                    .writes_through_parameters
                    .iter()
                    .flat_map(move |(param, fields)| {
                        let reference = h
                            .state
                            .get(param)
                            .and_then(|id| self.inputs.get(id))
                            .and_then(|input| self.types.get(input.ty.0 as usize));
                        self.relations.values().filter_map(move |relation| {
                            let TypeDef::Reference {
                                kind: RefKind::Writable { row_type, field },
                            } = reference?
                            else {
                                return None;
                            };
                            if *row_type != relation.row_type || !fields.contains(field) {
                                return None;
                            }
                            relation.fields.get(field)?.write_ceiling
                        })
                    });
            direct.chain(through)
        })
    }

    /// Finds field contracts on direct writes and the local backing columns
    /// of writable parameters. Admission resolves the installed inputs again.
    pub fn field_actions(&self, handler: HandlerId) -> impl Iterator<Item = &PolicyAtom> {
        let mut seen = PlanKeys::new();
        self.write_ceilings(handler)
            .filter(move |id| seen.insert(*id))
            .filter_map(|id| self.policies.get(&id)?.condition(atom_kind::UI_ACTION))
            .filter(move |atom| atom.binds(handler))
    }

    /// Whether the verb or a field it can write requires a reviewed press.
    pub fn needs_gesture(&self, verb: &ExportVerb) -> bool {
        let caller = verb.caller_requirements;
        self.interface.reviewed_writers.contains(&verb.handler)
            || self.interface.trusted_actions.contains_key(&verb.handler)
            || caller.is_some_and(|id| self.policies[&id].condition(atom_kind::UI_ACTION).is_some())
            || self.field_actions(verb.handler).next().is_some()
    }

    /// A principal in an inactive arm has no value. Recognize only the
    /// compiler's direct read of the present principal, with no fallback.
    pub fn captured_principal(&self, function: FunctionId) -> Option<FieldId> {
        let body = &self.functions.get(function.0 as usize)?.body;
        let [read, present, choose] = body.instructions.as_slice() else {
            return None;
        };
        let Operation::RowGet {
            row: ValueId(0),
            field,
        } = read.operation
        else {
            return None;
        };
        let Operation::If {
            condition: ValueId(2),
            yes,
            no,
        } = &choose.operation
        else {
            return None;
        };
        let [get] = yes.body.instructions.as_slice() else {
            return None;
        };
        let Operation::OptionalGet { value } = get.operation else {
            return None;
        };
        (body.parameters.len() == 1
            && matches!(self.types.get(choose.result?.0 as usize), Some(TypeDef::Principal))
            && matches!(present.operation, Operation::OptionalIsSome { value: ValueId(1) })
            && yes.arguments.get(value.0 as usize) == Some(&ValueId(1))
            && matches!(yes.body.exit, Exit::Yield { value: Some(id) } if id.0 as usize == yes.body.parameters.len())
            && no.body.instructions.is_empty()
            && matches!(no.body.exit, Exit::InvalidValue)
            && matches!(body.exit, Exit::Return { value: Some(ValueId(3)) }))
            .then_some(field)
    }

    /// A change of access requires a reviewed press even when the handler
    /// writes no field of its own. Leaving needs only the caller's entry.
    pub fn reviews_membership(&self, id: HandlerId) -> bool {
        self.handlers.get(&id).is_some_and(|h| {
            h.effects.sends.iter().any(
                |s| matches!(s, EventTarget::Space { action } if *action != SpaceAction::Leave),
            )
        })
    }

    /// Adds bound field writers to the routing index. An export alone
    /// supplies no evidence of a press.
    pub fn bound_field_writers(&self) -> impl Iterator<Item = HandlerId> {
        let named = self
            .policies
            .values()
            .any(|p| p.condition(atom_kind::UI_ACTION).is_some());
        self.handlers.iter().filter_map(move |(&id, h)| {
            (h.bound
                && (self.reviews_membership(id)
                    || named && self.field_actions(id).next().is_some()))
            .then_some(id)
        })
    }

    /// Lists the contract of each reviewed writer with its handler.
    pub fn writer_actions(&self) -> impl Iterator<Item = (HandlerId, UiContract)> {
        self.policies
            .values()
            .filter_map(|p| p.authorized_writers.as_ref())
            .flat_map(|w| &w.clauses)
            .flat_map(|clause| &clause.alternatives)
            .filter_map(|a| {
                let (id, required) = a.writer()?;
                Some((id, required?))
            })
    }

    /// The alternatives for which a named export cannot substitute for a template.
    pub fn template_actions(&self, handler: HandlerId) -> impl Iterator<Item = UiContract> {
        self.writer_actions()
            .filter_map(move |(id, contract)| (id == handler).then_some(contract))
    }
}
