//! Verifies carried evidence before applying declarations. The same class
//! numbers are used across the space and its private layouts.

use commonfabric_core_kernel::{
    Atom, IntegrityAtom, IntegrityPattern, Label, LabelDictionary, integrity_satisfies_floor,
    join_confidentiality,
};

use super::*;

#[derive(Clone)]
pub(super) struct Classes {
    pub(super) shapes: Vec<FactoredLabel>,
    ids: std::collections::HashMap<FactoredLabel, u32>,
}

impl Classes {
    pub fn open(home: &Store) -> Result<Self> {
        let labels = LabelStore::open(home)?;
        let mut classes = Self {
            shapes: vec![],
            ids: std::collections::HashMap::new(),
        };
        classes.intern(FactoredLabel::default())?;
        while let Some(label) = labels.class_shape(classes.shapes.len() as u32) {
            classes.intern(label.clone())?;
        }
        Ok(classes)
    }

    pub fn get(&self, id: u32) -> Result<&FactoredLabel> {
        self.shapes.get(id as usize).ok_or(Error::InvalidLabel(id))
    }

    pub fn intern(&mut self, label: FactoredLabel) -> Result<u32> {
        if let Some(&id) = self.ids.get(&label) {
            return Ok(id);
        }
        let id = u32::try_from(self.shapes.len()).map_err(|_| Error::InvalidGeneration)?;
        self.ids.insert(label.clone(), id);
        self.shapes.push(label);
        Ok(id)
    }

    pub fn persist(&self, store: &mut Store) -> Result<()> {
        let mut labels = LabelStore::open(store)?;
        if self.shapes.len() == 1 {
            return Ok(());
        }
        labels.write(store, |tx| {
            for (id, label) in self.shapes.iter().enumerate() {
                if tx.intern_class_shape(label)? as usize != id {
                    return Err(commonfabric_core_store::labels::Error::Write(
                        "Label dictionary changed",
                    ));
                }
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn defaults(&mut self, plan: &ExecutablePlan) -> Result<()> {
        for relation in plan.relations.values() {
            for field in relation.fields.values().filter(|f| f.default.is_some()) {
                self.intern(declaration(plan, field.floor)?)?;
            }
        }
        Ok(())
    }

    /// Projects permanent field identifiers. An omitted default receives
    /// only the field's confidentiality, even on an authenticated row.
    pub fn project(
        &self,
        plan: &ExecutablePlan,
        relation: RelationId,
        row: &mut Row,
    ) -> Result<()> {
        Self::project_with(plan, relation, row, |_, label| {
            self.ids
                .get(&label)
                .copied()
                .ok_or(Error::InvalidGeneration)
        })
    }

    /// Releases resolve default labels only for values they materialize.
    /// A session-dependent default elsewhere has no principal during migration.
    pub fn project_for_migration(
        &mut self,
        plan: &ExecutablePlan,
        relation: RelationId,
        row: &mut Row,
    ) -> Result<()> {
        Self::project_with(plan, relation, row, |_, label| self.intern(label))
    }

    fn project_with(
        plan: &ExecutablePlan,
        relation: RelationId,
        row: &mut Row,
        mut class: impl FnMut(u32, FactoredLabel) -> Result<u32>,
    ) -> Result<()> {
        let def = &plan.relations[&relation];
        row.fields
            .retain(|id, _| def.fields.contains_key(&FieldId(*id)));
        row.field_labels
            .retain(|id, _| def.fields.contains_key(&FieldId(*id)));
        row.reference_labels
            .retain(|id, _| def.fields.contains_key(&FieldId(*id)));
        row.visibility.retain(|index, _| match index {
            Index::Declared(i) => def.indexes.contains_key(&SearchIndexId(*i)),
            Index::Inverse(i) => def.fields.contains_key(&FieldId(*i)),
            Index::Owner => true,
        });
        let missing = missing_defaults(plan, relation, |id| {
            // A required field has a label and no value if a wish or a link
            // supplied it. If it has a default now, that is its value.
            row.fields.contains_key(&id)
                || row.field_labels.contains_key(&id) && def.fields[&FieldId(id)].ty.optional
        })?;
        for given in missing {
            if let Some(value) = given.value {
                row.fields.insert(given.field, value);
            }
            row.field_labels
                .insert(given.field, class(given.field, given.label?)?);
        }
        Ok(())
    }

    /// Carries the evidence of the unchanged slot, without copying any
    /// evidence from the confidentiality bound.
    pub fn restrict(&mut self, class: u32, bound: u32) -> Result<u32> {
        if bound == 0 || class == bound {
            return Ok(class);
        }
        let a = self.get(class)?;
        let b = self.get(bound)?;
        let label = Label {
            confidentiality: join_confidentiality(a.confidentiality(), b.confidentiality()),
            integrity: a.integrity().to_vec(),
        };
        self.intern(
            FactoredLabel::new(
                label,
                a.exchange_units()
                    .iter()
                    .chain(b.exchange_units())
                    .cloned()
                    .collect(),
            )
            .map_err(|_| Error::InvalidLabel(class))?,
        )
    }

    /// Restricts who may know of `row` by the rules of the relation that it
    /// comes from. A stored row does not hold them, and the relation that it
    /// moves to can state others (LIFE-7).
    pub fn keep_existence(
        &mut self,
        plan: &ExecutablePlan,
        source: RelationId,
        row: &mut Row,
    ) -> Result<()> {
        for id in existence_rules(plan, source) {
            let bound = self.intern(declaration(plan, Some(id))?)?;
            row.labels.existence = self.restrict(row.labels.existence, bound)?;
        }
        Ok(())
    }

    /// Projects `row` for `plan` and applies the rules of the destination.
    ///
    /// A copy under an unchanged rule keeps its labels and evidence (LIFE-7).
    /// Reads apply the rule (LABEL-72), even when it names the current
    /// principal and the migration has none. A default that the installed
    /// plan already gives the row is copied without evidence (LIFE-6).
    /// A new default, a computed row or a changed rule requires a fresh check,
    /// but not in a field that has neither a value nor a label in this row. A
    /// nested field is always checked, because its value is in another field.
    pub fn apply(
        &mut self,
        current: &ExecutablePlan,
        plan: &ExecutablePlan,
        relation: RelationId,
        row: &mut Row,
        copied: bool,
        indexes: &[Index],
    ) -> Result<()> {
        let mut defaults = BTreeSet::new();
        Self::project_with(plan, relation, row, |field, label| {
            defaults.insert(field);
            self.intern(label)
        })?;
        let def = &plan.relations[&relation];
        let p = &def.policies;
        let installed = current.relations.get(&relation).filter(|_| copied);
        let rules = installed.map(|r| r.policies.clone()).unwrap_or_default();
        let kept = |before: Option<PolicyId>, id: PolicyId| {
            before == Some(id) && current.policies.get(&id) == plan.policies.get(&id)
        };
        let mut base = row.labels.declared;
        for (id, before) in [
            (p.declared_floor, rules.declared_floor),
            (p.write_ceiling, rules.write_ceiling),
            (p.authorship, rules.authorship),
            (p.authorized_writers, rules.authorized_writers),
            (p.represented_principal, rules.represented_principal),
        ] {
            let Some(id) = id else { continue };
            if !kept(before, id) {
                self.verify(
                    plan,
                    id,
                    Target::Relation(relation),
                    row.id,
                    row.labels.integrity,
                )?;
                let bound = self.intern(declaration(plan, Some(id))?)?;
                base = self.restrict(base, bound)?;
            }
        }
        row.labels.declared = base;
        row.labels.derived = self.restrict(row.labels.derived, base)?;
        row.labels.link = self.restrict(row.labels.link, base)?;
        row.labels.existence = self.restrict(row.labels.existence, base)?;
        if let Some(id) = p.existence
            && !kept(rules.existence, id)
        {
            self.verify(
                plan,
                id,
                Target::Existence(relation),
                row.id,
                row.labels.existence,
            )?;
            let bound = self.intern(declaration(plan, Some(id))?)?;
            row.labels.existence = self.restrict(row.labels.existence, bound)?;
        }
        for (&field, slot) in &def.fields {
            let mut class = row.field_labels.get(&field.0).copied().unwrap_or(
                if row.fields.contains_key(&field.0) {
                    row.labels.derived
                } else {
                    0
                },
            );
            class = self.restrict(class, base)?;
            // A row that has no value in the field claims nothing. The value of
            // a nested field is in another field.
            let claims = slot.nested_path.is_some()
                || row.fields.contains_key(&field.0)
                || row.field_labels.contains_key(&field.0);
            let before = installed.and_then(|r| r.fields.get(&field));
            // An `undefined` default has a label but no stored value. Both
            // plans can project it for the same row.
            let default = defaults.contains(&field.0)
                && (row.fields.contains_key(&field.0)
                    || before.is_none_or(|f| f.default.is_none()));
            for (id, before) in [
                (slot.floor, before.and_then(|f| f.floor)),
                (slot.write_ceiling, before.and_then(|f| f.write_ceiling)),
                (
                    slot.ty.requires_integrity,
                    before.and_then(|f| f.ty.requires_integrity),
                ),
            ] {
                let Some(id) = id else { continue };
                if default || !kept(before, id) {
                    if claims {
                        self.verify(plan, id, Target::Field(relation, field), row.id, class)?;
                    }
                    let bound = self.intern(declaration(plan, Some(id))?)?;
                    class = self.restrict(class, bound)?;
                }
            }
            if class != row.labels.derived || row.field_labels.contains_key(&field.0) {
                row.field_labels.insert(field.0, class);
            }
        }
        row.visibility.retain(|key, _| indexes.contains(key));
        for &index in indexes {
            let label = row
                .index_label(def, index, |id| self.shapes.get(id as usize))
                .ok_or(Error::InvalidGeneration)?;
            let class = self.intern(label)?;
            row.visibility.insert(index, class);
        }
        Ok(())
    }

    fn verify(
        &self,
        plan: &ExecutablePlan,
        policy: PolicyId,
        target: Target,
        row: RowId,
        class: u32,
    ) -> Result<()> {
        let p = &plan.policies[&policy];
        if p.authorship.is_some()
            || p.represented_principal.is_some()
            || p.authorized_writers.is_some()
            || !satisfies(&p.integrity, self.get(class)?.integrity())
        {
            return Err(Error::Integrity {
                target,
                row,
                policy,
            });
        }
        Ok(())
    }
}

fn satisfies(expr: &IntegrityExpr, evidence: &[IntegrityAtom]) -> bool {
    match expr {
        IntegrityExpr::None => true,
        IntegrityExpr::All { terms } => terms.iter().all(|e| satisfies(e, evidence)),
        IntegrityExpr::Any { terms } => terms.iter().any(|e| satisfies(e, evidence)),
        IntegrityExpr::Atom { atom } => {
            if !atom.guards.is_empty() || !atom.evidence.is_empty() {
                return false;
            }
            let [AtomParameter::Principal { value }] = atom.parameters.as_slice() else {
                return false;
            };
            let Ok(subject) = String::from_utf16(&value.to_utf16()) else {
                return false;
            };
            let pattern = match atom.kind {
                atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                    sender: Some(subject),
                    message_id: None,
                },
                atom_kind::AUTHORED_FOR => IntegrityPattern::AuthoredFor { principal: subject },
                atom_kind::REPRESENTS_PRINCIPAL => {
                    IntegrityPattern::RepresentsPrincipal { subject }
                }
                _ => return false,
            };
            integrity_satisfies_floor(evidence, &[pattern], &Default::default())
        }
    }
}

/// The rules of a relation that restrict who may know of its rows. Every read
/// of a row adds them, and its ceiling is one (LABEL-80).
pub(super) fn existence_rules(
    plan: &ExecutablePlan,
    relation: RelationId,
) -> impl Iterator<Item = PolicyId> {
    let policies = &plan.relations[&relation].policies;
    let ids = [
        policies.declared_floor,
        policies.existence,
        policies.write_ceiling,
    ];
    ids.into_iter().flatten()
}

/// The default that a plan declares for a field.
pub struct FieldDefault {
    pub field: u32,
    /// A default of `undefined` has no value.
    pub value: Option<Stored>,
    /// The confidentiality of the field, or an error where it depends on the
    /// person or on the time.
    pub label: Result<FactoredLabel>,
}

/// The defaults that `plan` declares for the fields that a row lacks.
pub fn missing_defaults(
    plan: &ExecutablePlan,
    relation: RelationId,
    has: impl Fn(u32) -> bool,
) -> Result<Vec<FieldDefault>> {
    let mut missing = vec![];
    for (id, field) in &plan.relations[&relation].fields {
        let Some(default) = field.default.filter(|_| !has(id.0)) else {
            continue;
        };
        let Constant::Value { value, .. } = &plan.constants[default.0 as usize] else {
            return Err(Error::InvalidGeneration);
        };
        let datum = crate::eval::constant_datum(value, &LabelDictionary::new().public());
        let value = if !matches!(*datum.value, crate::Value::Undefined)
            || matches!(plan.types[field.ty.ty.0 as usize], TypeDef::Unit)
        {
            Some(crate::client::encode_field(plan, field.ty.ty, &datum)?)
        } else {
            None
        };
        missing.push(FieldDefault {
            field: id.0,
            value,
            label: declaration(plan, field.floor),
        });
    }
    Ok(missing)
}

pub(super) fn declaration(
    plan: &ExecutablePlan,
    policy: Option<PolicyId>,
) -> Result<FactoredLabel> {
    let Some(id) = policy else {
        return Ok(FactoredLabel::default());
    };
    let mut label = Label::default();
    for clause in &plan.policies[&id].confidentiality.clauses {
        let mut alternatives = vec![];
        for atom in &clause.alternatives {
            match crate::cfc::lower_atom(atom.clone())? {
                Some(Atom::Expires(_) | Atom::Ttl(_)) | None => {
                    return Err(Error::UnsupportedPolicy(id));
                }
                Some(atom) => alternatives.push(atom),
            }
        }
        label.confidentiality.push(alternatives);
    }
    FactoredLabel::new(label, vec![]).map_err(|_| Error::UnsupportedPolicy(id))
}

#[test]
fn a_stored_value_keeps_the_claim_an_upgrade_requires() {
    let subject = |name: &str| AtomParameter::Principal { value: name.into() };
    let requires = |kind, parameter| IntegrityExpr::Atom {
        atom: PolicyAtom {
            kind,
            parameters: vec![parameter],
            guards: Default::default(),
            evidence: Default::default(),
        },
    };
    let direct = requires(atom_kind::AUTHORED_BY, subject("alice"));
    let either = requires(atom_kind::AUTHORED_FOR, subject("alice"));
    let represents = requires(atom_kind::REPRESENTS_PRINCIPAL, subject("alice"));
    let by_alice = [IntegrityAtom::AuthoredBy {
        sender: "alice".into(),
        message_id: None,
    }];
    let for_alice = [IntegrityAtom::AuthoredFor {
        principal: "alice".into(),
        delegate: "agent".into(),
    }];
    let as_alice = [IntegrityAtom::RepresentsPrincipal {
        subject: "alice".into(),
    }];
    // The claims that satisfy each requirement, in the order above.
    for (required, expected) in [
        (&direct, [true, false, false]),
        (&either, [true, true, false]),
        (&represents, [false, false, true]),
        (
            &requires(atom_kind::AUTHORED_FOR, subject("bob")),
            [false; 3],
        ),
        // Neither names a claim about one known principal.
        (&requires(atom_kind::HANDLER, subject("alice")), [false; 3]),
        (
            &requires(
                atom_kind::AUTHORED_FOR,
                AtomParameter::Context {
                    value: ContextValue::Principal,
                },
            ),
            [false; 3],
        ),
    ] {
        let actual =
            [&by_alice, &for_alice, &as_alice].map(|evidence| satisfies(required, evidence));
        assert_eq!(actual, expected, "{required:?}");
    }
    let terms = vec![direct, represents];
    let any = IntegrityExpr::Any {
        terms: terms.clone(),
    };
    let all = IntegrityExpr::All { terms };
    assert!(satisfies(&any, &by_alice));
    assert!(!satisfies(&all, &by_alice));
    assert!(satisfies(&all, &[by_alice.as_slice(), &as_alice].concat()));
}
