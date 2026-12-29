//! Resolves the live declarations attached to installed relation and field IDs.
//! Only self-contained policy atoms and the current person can be evaluated
//! here. Missing bindings, contextual rules and ambiguous plan versions fail
//! closed.

#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashMap};

use commonfabric_core_ir::plan::{
    AtomParameter, ContextValue, FieldId, IntegrityExpr, PolicyDef, PolicyId, SearchIndexId,
    atom_kind,
};
use commonfabric_core_kernel::{
    Atom, FactoredLabel, IntegrityAtom, IntegrityPattern, Label, LabelDictionary, can_write,
    integrity_satisfies_floor, join_confidentiality,
};

use crate::{
    LabelClassId,
    binding::{self, Row, Store, Writer},
    events::PrincipalId,
    labels::{self, LabelStore, PolicyKey, PolicySet},
    log::PlaneRecord,
    schema::{Index, RelationKey},
};

use super::{Error, Input, Location, Result, declarations::Declarations};

/// An unmet requirement, with the exact declaration that imposed it.
#[derive(Debug, Eq, PartialEq)]
pub struct FloorFailure {
    pub location: Location,
    pub policy: PolicyKey,
    pub required: IntegrityPattern,
}

#[derive(Default)]
struct Declaration {
    label: Label,
    floor: Vec<IntegrityPattern>,
}

/// Resolves a declaration, for a value with this label if there is one. A
/// clause that names the current person adds nobody to a stored value. The
/// value keeps the people that its label names, so an undo or a branch never
/// puts another person in their place.
fn resolve(
    key: PolicyKey,
    definition: &PolicyDef,
    data: Option<&FactoredLabel>,
    projected: bool,
) -> Result<Declaration> {
    let unavailable = || Error::PolicyUnavailable(key);
    if definition.authorship.is_some()
        || definition.represented_principal.is_some()
        || definition.authorized_writers.is_some()
    {
        return Err(unavailable());
    }
    let principal = |a: &commonfabric_core_ir::plan::PolicyAtom| {
        if !a.guards.is_empty() || !a.evidence.is_empty() {
            return Err(unavailable());
        }
        let [AtomParameter::Principal { value }] = a.parameters.as_slice() else {
            return Err(unavailable());
        };
        String::from_utf16(&value.to_utf16()).map_err(|_| unavailable())
    };
    let mut result = Declaration::default();
    for clause in &definition.confidentiality.clauses {
        // Only the projection can resolve a live role. It evaluates the
        // entire clause, including any named readers alongside the role.
        if projected
            && clause.alternatives.iter().any(|atom| {
                atom.kind == atom_kind::USER
                    && atom.guards.is_empty()
                    && atom.evidence.is_empty()
                    && matches!(atom.parameters.as_slice(), [AtomParameter::Input { .. }])
            })
        {
            continue;
        }
        let mut alternatives = Vec::new();
        let mut current = false;
        for a in &clause.alternatives {
            alternatives.push(match a.kind {
                atom_kind::USER if names_current(a) => {
                    current = true;
                    continue;
                }
                atom_kind::USER => Atom::User(principal(a)?),
                atom_kind::SERVICE => Atom::Service(principal(a)?),
                atom_kind::DISPLAYABLE_TO_USER => Atom::DisplayableToUser(principal(a)?),
                _ => return Err(unavailable()),
            });
        }
        if current {
            let mut carried = data.ok_or_else(unavailable)?.confidentiality().iter();
            let Some(clause) = carried.find(|clause| carries(clause, &alternatives)) else {
                continue;
            };
            alternatives.clone_from(clause);
        }
        result.label.confidentiality.push(alternatives);
    }
    let mut pending = vec![&definition.integrity];
    while let Some(expr) = pending.pop() {
        match expr {
            IntegrityExpr::None => (),
            IntegrityExpr::All { terms } => pending.extend(terms),
            IntegrityExpr::Atom { atom } => result.floor.push(match atom.kind {
                atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                    sender: Some(principal(atom)?),
                    message_id: None,
                },
                atom_kind::AUTHORED_FOR => IntegrityPattern::AuthoredFor {
                    principal: principal(atom)?,
                },
                atom_kind::REPRESENTS_PRINCIPAL => IntegrityPattern::RepresentsPrincipal {
                    subject: principal(atom)?,
                },
                _ => return Err(unavailable()),
            }),
            IntegrityExpr::Any { .. } => return Err(unavailable()),
        }
    }
    Ok(result)
}

/// Whether an atom stands for the current person.
fn names_current(atom: &commonfabric_core_ir::plan::PolicyAtom) -> bool {
    atom.guards.is_empty()
        && atom.evidence.is_empty()
        && matches!(
            atom.parameters.as_slice(),
            [AtomParameter::Context {
                value: ContextValue::Principal
            }]
        )
}

/// Whether a clause consists of these alternatives and at most one more person.
/// That person can already be one of the alternatives.
fn carries(clause: &[Atom], alternatives: &[Atom]) -> bool {
    let mut others = clause.iter().filter(|atom| !alternatives.contains(atom));
    alternatives.iter().all(|atom| clause.contains(atom))
        && others
            .next()
            .is_none_or(|atom| matches!(atom, Atom::User(_)))
        && others.next().is_none()
}

// LABEL-53. A proposed conjunction must entail the live confidentiality
// clauses and retain or strengthen every integrity requirement.
fn tighten(key: PolicyKey, current: &PolicyDef, proposed: &PolicyDef) -> Result<()> {
    let old = resolve(key, current, None, false)?;
    let new = resolve(key, proposed, None, false)?;
    if !can_write(&old.label, &new.label)
        || !labels::retains_floor(&current.integrity, &proposed.integrity)
    {
        return Err(Error::PolicyLoosening(key));
    }
    Ok(())
}

/// Only a restore replaces the carried evidence. Rehearsed writes come
/// from the trusted branch executor and still require writer-fit.
pub(super) enum Action<'a> {
    Project,
    Inspect,
    Branch(PrincipalId),
    Restore(Input, &'a binding::LaterColumns<'a>),
}

/// One preflight over a stable main line. New class IDs are provisional
/// until the sequencer writes the dictionary in the same transaction.
pub(super) struct Policy {
    labels: LabelStore,
    declarations: Declarations,
    changes: PolicySet,
    staged: Vec<FactoredLabel>,
    ids: HashMap<FactoredLabel, LabelClassId>,
    pub failures: Vec<FloorFailure>,
    /// The labels that `overrides` declare for what was checked.
    raised: Label,
}

impl Policy {
    pub fn load(store: &Store, changes: &PolicySet) -> Result<Self> {
        let labels = LabelStore::open(store)?;
        let recorded = labels.policies().clone();
        let mut policy = Self {
            labels,
            declarations: Declarations::load(store, recorded)?,
            changes: PolicySet::new(),
            staged: vec![],
            ids: HashMap::new(),
            failures: vec![],
            raised: Label::default(),
        };
        for (&key, def) in changes {
            policy.propose(key, def.clone())?;
        }
        Ok(policy)
    }

    /// Names people who can have rows of their own on a branch alone.
    pub fn with_people(mut self, people: impl IntoIterator<Item = [u8; 32]>) -> Self {
        self.declarations.people = people.into_iter().collect();
        self
    }

    pub fn propose(&mut self, key: PolicyKey, def: PolicyDef) -> Result<()> {
        for current in self.declarations.replaced(key)? {
            tighten(key, current, &def)?;
        }
        self.declarations.overrides.insert(key, def.clone());
        self.changes.insert(key, def);
        Ok(())
    }

    fn class(&self, id: LabelClassId) -> Result<FactoredLabel> {
        if id == 0 {
            return Ok(FactoredLabel::default());
        }
        self.labels
            .class_shape(id)
            .cloned()
            .ok_or_else(|| labels::Error::Write("Unknown row label class").into())
    }

    /// Checks that `reader` may read a row under the policies that a branch
    /// proposes or that the space recorded, and that the row meets every
    /// requirement. A projection applies the labels of the row and the
    /// declarations of its plan, but not these policies.
    pub fn check_raised(
        &mut self,
        store: &Store,
        relation: RelationKey,
        row: &Row,
        reader: &commonfabric_core_kernel::Clearance,
        actor: PrincipalId,
    ) -> Result<()> {
        self.raised = Label::default();
        self.prepare(
            store,
            relation,
            &mut row.clone(),
            None,
            None,
            Action::Project,
        )?;
        let failures = std::mem::take(&mut self.failures);
        let raised = FactoredLabel::new(std::mem::take(&mut self.raised), vec![])?;
        if !reader.allows(&raised) {
            return Err(Error::Unauthorized(actor));
        }
        if !failures.is_empty() {
            return Err(Error::Floors(failures));
        }
        Ok(())
    }

    pub fn readable(
        &self,
        class: LabelClassId,
        clearance: &commonfabric_core_kernel::Clearance,
    ) -> Result<bool> {
        let first = self.labels.next_class(0)?;
        let effective = match class.checked_sub(first) {
            Some(index) => self
                .staged
                .get(index as usize)
                .cloned()
                .ok_or(labels::Error::Write("Unknown rehearsal label"))?,
            None => self.class(class)?,
        };
        Ok(clearance.allows(&effective))
    }

    fn intern(&mut self, label: FactoredLabel) -> Result<LabelClassId> {
        if label == FactoredLabel::default() {
            return Ok(0);
        }
        if let Some(id) = self
            .labels
            .find_class(&label)
            .or_else(|| self.ids.get(&label).copied())
        {
            return Ok(id);
        }
        let id = self.labels.next_class(self.staged.len())?;
        self.ids.insert(label.clone(), id);
        self.staged.push(label);
        Ok(id)
    }

    pub fn records(&self) -> Result<Vec<PlaneRecord>> {
        let mut position = self.labels.position().policy;
        self.changes
            .iter()
            .map(|(&key, def)| {
                position += 1;
                Ok(PlaneRecord::Policy {
                    id: position,
                    record: labels::encode_policy(key, def)?,
                })
            })
            .collect()
    }

    pub fn persist(self, writer: &Writer<'_>) -> binding::Result<()> {
        let write = || -> labels::Result<()> {
            let mut tx = self.labels.batch_writer(writer)?;
            for class in self.staged {
                if tx.intern_class_shape(&class)? != self.ids[&class] {
                    return Err(labels::Error::Write(
                        "Label dictionary moved during preflight",
                    ));
                }
            }
            for (key, def) in self.changes {
                tx.record_policy(key, def)?;
            }
            Ok(())
        };
        write().map_err(|e| binding::Error::Io(std::io::Error::other(e)))
    }

    /// Checks a membership or field write against the declarations of one plan
    /// and returns its declared floor.
    fn check(
        &mut self,
        plan: usize,
        location: Location,
        evidence: &[IntegrityAtom],
        data: &FactoredLabel,
        writing: bool,
        projecting: bool,
    ) -> Result<Label> {
        let relation = location.relation;
        let def = &self.declarations.plan(plan).relations[&relation.relation];
        let p = &def.policies;
        if writing
            && (p.authorized_writers.is_some()
                || p.authorship.is_some()
                || p.represented_principal.is_some())
        {
            return Err(Error::WriteDenied(location));
        }
        let field = location
            .field
            .map(|id| {
                def.fields
                    .get(&FieldId(id))
                    .ok_or(Error::Undeclared(location))
            })
            .transpose()?;
        let floor = field.and_then(|f| f.floor);
        let ceiling = field.and_then(|f| f.write_ceiling).or(p.write_ceiling);
        let mut declared = Label::default();
        let mut seen = BTreeSet::<PolicyId>::new();
        for id in [
            p.declared_floor,
            p.existence,
            floor,
            field.and_then(|f| f.ty.requires_integrity),
            ceiling,
        ]
        .into_iter()
        .flatten()
        {
            if !seen.insert(id) {
                continue;
            }
            let key = (relation.lineage, id);
            let projected = projecting && !self.declarations.overrides.contains_key(&key);
            let rule = resolve(
                key,
                self.declarations.policy(plan, key)?,
                Some(data),
                projected,
            )?;
            for required in rule.floor {
                if !integrity_satisfies_floor(
                    evidence,
                    std::slice::from_ref(&required),
                    &Default::default(),
                ) {
                    self.failures.push(FloorFailure {
                        location,
                        policy: key,
                        required,
                    });
                }
            }
            if writing && Some(id) == ceiling {
                let mut dictionary = LabelDictionary::new();
                let source = dictionary.intern(data.clone())?;
                let destination = dictionary.intern(rule.label.clone())?;
                if !dictionary.can_write_ids(&source, &destination)? {
                    return Err(Error::WriteDenied(location));
                }
            }
            if [p.declared_floor, p.existence, floor].contains(&Some(id))
                || (location.field.is_none() && p.write_ceiling == Some(id))
            {
                let clauses = &rule.label.confidentiality;
                declared.confidentiality = join_confidentiality(&declared.confidentiality, clauses);
                if self.declarations.overrides.contains_key(&key) {
                    self.raised.confidentiality =
                        join_confidentiality(&self.raised.confidentiality, clauses);
                }
            }
        }
        Ok(declared)
    }

    /// Checks live and rehearsal floors when a source lookup misses.
    pub fn public_absence(
        &mut self,
        store: &Store,
        relation: RelationKey,
        id: [u8; 32],
    ) -> Result<bool> {
        let plan = self.declarations.select(store, relation, None)?;
        let floor = self.check(
            plan,
            Location {
                relation,
                id,
                field: None,
            },
            &[],
            &FactoredLabel::default(),
            false,
            false,
        )?;
        Ok(self.failures.is_empty() && floor.confidentiality.is_empty())
    }

    pub fn delete(
        &mut self,
        store: &Store,
        relation: RelationKey,
        row: &Row,
        evidence: &[IntegrityAtom],
    ) -> Result<()> {
        let plan = self.plan(store, relation, row)?;
        self.check(
            plan,
            Location {
                relation,
                id: row.id,
                field: None,
            },
            evidence,
            &self.class(row.labels.existence)?,
            true,
            false,
        )?;
        Ok(())
    }

    fn plan(&mut self, store: &Store, relation: RelationKey, row: &Row) -> Result<usize> {
        self.declarations
            .select(store, relation, Some((row.owner, row.partition)))
    }

    /// A policy migration verifies carried evidence on every row. A restore
    /// checks only the slots it writes. It uses fresh evidence for restored
    /// values and no writer evidence for defaults on later columns (LIFE-6).
    pub fn prepare(
        &mut self,
        store: &Store,
        relation: RelationKey,
        row: &mut Row,
        live: Option<&Row>,
        partial: Option<(&Row, &BTreeSet<u32>)>,
        action: Action<'_>,
    ) -> Result<()> {
        let location = Location {
            relation,
            id: row.id,
            field: None,
        };
        let (actor, fresh) = match action {
            Action::Inspect | Action::Project => (None, None),
            Action::Branch(actor) => (Some(actor), None),
            Action::Restore(input, _) => (Some(input.actor), Some(author(input))),
        };
        // DATA-57. Reinstating a statement is a write by its issuer.
        if let Some(actor) = actor
            && row.issuer.is_some_and(|issuer| issuer != actor.0)
        {
            return Err(Error::WriteDenied(location));
        }
        let previous = self.class(row.labels.integrity)?;
        let evidence = fresh.as_deref().unwrap_or(previous.integrity());
        let mut base = self.class(row.labels.declared)?;
        if let Some(current) = live {
            base = combine(&base, &self.class(current.labels.declared)?, &[])?;
        }
        let derived = self.class(row.labels.derived)?;
        let plan = self.plan(store, relation, row)?;
        let rule = self.check(
            plan,
            location,
            evidence,
            &combine(&base, &derived, &[])?,
            actor.is_some(),
            matches!(action, Action::Project),
        )?;
        let declared = combine(&base, &FactoredLabel::new(rule, vec![])?, &[])?;
        let old = combine(
            &declared,
            &derived,
            fresh.as_deref().unwrap_or(derived.integrity()),
        )?;
        row.labels.declared = self.intern(declared.clone())?;
        row.labels.derived = self.intern(old.clone())?;
        row.labels.integrity = self.intern(combine(&previous, &declared, evidence)?)?;
        for class in [&mut row.labels.existence, &mut row.labels.link] {
            let prior = self.class(*class)?;
            *class = self.intern(combine(
                &prior,
                &declared,
                fresh.as_deref().unwrap_or(prior.integrity()),
            )?)?;
        }
        let all;
        // Partial undo keeps the live header. Its restored fields also
        // carry the effective confidentiality of the earlier header.
        let (selected, source) = match partial {
            Some((prior, fields)) => {
                let base = combine(
                    &self.class(prior.labels.declared)?,
                    &self.class(prior.labels.derived)?,
                    &[],
                )?;
                (fields, combine(&old, &base, &[])?)
            }
            None => {
                all = row
                    .fields
                    .keys()
                    .chain(row.field_labels.keys())
                    .copied()
                    .collect();
                (&all, old)
            }
        };
        for &id in selected {
            let at = Location {
                field: Some(id),
                ..location
            };
            // Another version can declare a column that the table has lost.
            if matches!(action, Action::Restore(_, later) if !later.is_stored(id)) {
                return Err(Error::WriteDenied(at));
            }
            let label = match row.field_labels.get(&id) {
                Some(&class) => self.class(class)?,
                None => source.clone(),
            };
            // LIFE-6. A literal for a column added after the restored
            // version still faces the current floor without writer evidence.
            let integrity = if matches!(action, Action::Restore(_, later) if later.contains(id)) {
                &[][..]
            } else {
                fresh.as_deref().unwrap_or(label.integrity())
            };
            let data = combine(&label, &source, integrity)?;
            let declaring = self.declarations.having(store, plan, relation, |def| {
                def.fields.contains_key(&FieldId(id))
            })?;
            let rule = self.check(
                declaring,
                at,
                integrity,
                &data,
                actor.is_some(),
                matches!(action, Action::Project),
            )?;
            // A label without a value stays too. Without it, everybody who may
            // read the row would learn that there is no value.
            if !row.fields.contains_key(&id) && !row.field_labels.contains_key(&id) {
                continue;
            }
            let value = combine(&data, &FactoredLabel::new(rule, vec![])?, integrity)?;
            let class = self.intern(value.clone())?;
            if class != 0 || row.field_labels.contains_key(&id) {
                row.field_labels.insert(id, class);
            }
            if let Some(reference) = row.reference_labels.get_mut(&id) {
                for class in [&mut reference.link, &mut reference.supplier] {
                    let prior = self.class(*class)?;
                    *class = self.intern(combine(
                        &prior,
                        &value,
                        fresh.as_deref().unwrap_or(prior.integrity()),
                    )?)?;
                }
            }
        }
        if let Action::Restore(_, later) = action {
            // The version that wrote the row can have had other indexes. The
            // loop below computes the class of each entry from the table's.
            row.visibility = later.indexes().map(|index| (index, 0)).collect();
        }
        let first = self.labels.next_class(0)?;
        let public = FactoredLabel::default();
        for index in row.visibility.keys().copied().collect::<Vec<_>>() {
            let resolve = |id: u32| {
                if id == 0 {
                    Some(&public)
                } else {
                    self.labels
                        .class_shape(id)
                        .or_else(|| self.staged.get(id.checked_sub(first)? as usize))
                }
            };
            let shape = if let Action::Restore(_, later) = action {
                row.key_label(later.index_keys(index), resolve)
            } else {
                let declaring = match index {
                    Index::Declared(id) => {
                        let index = SearchIndexId(id);
                        self.declarations.ordering(store, plan, relation, index)?
                    }
                    _ => plan,
                };
                let def = &self.declarations.plan(declaring).relations[&relation.relation];
                row.index_label(def, index, resolve)
            };
            let shape = shape.ok_or(labels::Error::Write("Unknown index label class"))?;
            row.visibility.insert(index, self.intern(shape)?);
        }
        Ok(())
    }
}

pub(super) fn author(input: Input) -> Vec<IntegrityAtom> {
    input
        .author
        .map(|resolve| IntegrityAtom::AuthoredBy {
            sender: resolve(input.actor),
            message_id: None,
        })
        .into_iter()
        .collect()
}

// LIFE-19. Keep exchange units intact. Only this input supplies integrity.
// RULING-PENDING(LIFE-19)
fn combine(
    a: &FactoredLabel,
    b: &FactoredLabel,
    integrity: &[IntegrityAtom],
) -> Result<FactoredLabel> {
    Ok(FactoredLabel::new(
        Label {
            confidentiality: join_confidentiality(a.confidentiality(), b.confidentiality()),
            integrity: integrity.to_vec(),
        },
        a.exchange_units()
            .iter()
            .chain(b.exchange_units())
            .cloned()
            .collect(),
    )?)
}
