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

record! {
    /// A conjunction of clauses, each containing alternative atoms.
    Confidentiality {
        clauses: PlanKeys<PolicyClause>,
    }
}

record! {
    #[derive(Ord, PartialOrd)]
    PolicyClause {
        alternatives: PlanKeys<PolicyAtom>,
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
