//! Checks the values that a handler or a caller gives a new instance (§8.15.4).
//!
//! The default that a pattern declares needs no writer and no press. A supplied
//! value is an ordinary write of its field, also if it equals the default.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::cfc::{
    Creator, Unproven, first_write, guards_writer, integrity_floor, unwrap_singleton,
};
use commonfabric_core_exec::runtime::{Change, Staged};
use commonfabric_core_exec::{Datum, Reference, Value};
use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldDef, FieldId, FieldUse, InputId, IntegrityExpr, PlanHash, PolicyId,
    RelationId,
};
use commonfabric_core_kernel::{
    FactoredLabel, IntegrityAtom, Label, LabelDictionary, integrity_satisfies_floor,
};
use commonfabric_core_store::instances::Binding;
use commonfabric_core_store::schema::outcome::ReasonClass;

/// A supplied value that lacks what its field declares.
#[derive(Debug, Eq, PartialEq)]
pub struct Refused {
    /// The field, as the compiler lock names it.
    field: String,

    lacks: Lack,

    /// Whether the field has a default to start with.
    default: bool,

    /// Inputs of the same pattern and type that a creator may give a value.
    free: Vec<String>,
}

/// Why a page signs no press for a first value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Unsigned {
    /// The plan of the creating pattern does not name the press. An older
    /// compiler made it.
    Older,

    /// The creating pattern got the new one as a value, so its plan cannot name
    /// the press. Passing such a value on is an open problem.
    Handed,
}

#[derive(Debug, Eq, PartialEq)]
enum Lack {
    Writer(Vec<String>),
    Press {
        action: String,
        surface: String,

        /// Why a press at the creation does not count, if one was possible.
        unsigned: Option<Unsigned>,
    },
    Owner,
}

impl Refused {
    /// Whether the field asks for a confirmed press.
    pub fn needs_press(&self) -> bool {
        matches!(self.lacks, Lack::Press { .. })
    }

    /// The creating pattern got the new one as a value.
    pub fn handed(mut self) -> Self {
        if let Lack::Press { unsigned, .. } = &mut self.lacks {
            *unsigned = Some(Unsigned::Handed);
        }
        self
    }
}

impl Display for Refused {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "A new instance cannot start with a value for {}, because ",
            self.field
        )?;
        match &self.lacks {
            Lack::Writer(handlers) if handlers.is_empty() => {
                write!(
                    f,
                    "the field declares a condition that nobody can meet here"
                )?;
            }
            Lack::Writer(handlers) => write!(f, "only {} may write it", handlers.join(" or "))?,
            Lack::Press {
                action, surface, ..
            } => write!(
                f,
                "only a person's press may set it: the control {action:?} on the surface {surface:?}"
            )?,
            Lack::Owner => write!(f, "only the person that the field names may write it")?,
        }
        if let Lack::Press {
            action,
            unsigned: Some(unsigned),
            ..
        } = &self.lacks
        {
            match unsigned {
                Unsigned::Older => write!(
                    f,
                    ". A press on {action:?} at the creation does not count, because the pattern \
                     that creates the instance was saved before such presses were signed. Save it \
                     again"
                )?,
                Unsigned::Handed => write!(
                    f,
                    ". A pattern that gets another pattern as a value cannot pass on a value for \
                     such a field"
                )?,
            }
        }
        if !self.default {
            write!(f, ". Declare a default for the field")?;
        }
        write!(
            f,
            ". Leave the value out, so that the field starts with its default, "
        )?;
        match &self.lacks {
            Lack::Press { .. } => write!(f, "and let the person press the control")?,
            _ => write!(f, "and write it afterwards")?,
        }
        match self.free.as_slice() {
            [] => write!(f, ", or declare an ordinary input for the first value."),
            free => write!(
                f,
                ", or pass it in a field without this protection, such as {}.",
                free.join(" or ")
            ),
        }
    }
}

impl std::error::Error for Refused {}

/// What a refusal says about the field.
struct Place {
    field: String,
    default: bool,
    free: Vec<String>,
}

impl Place {
    fn of_a_row(field: String) -> Self {
        Self {
            field,
            default: true,
            free: vec![],
        }
    }
}

/// The new pattern, whose fields the values are for.
pub struct Fields<'a> {
    plan: &'a ExecutablePlan,
    lock: &'a PlanLock,
    columns: BTreeMap<InputId, FieldUse>,
}

impl<'a> Fields<'a> {
    /// Returns `None` if the lock does not describe the plan.
    pub fn new(plan: &'a ExecutablePlan, lock: &'a PlanLock) -> Option<Self> {
        let columns =
            crate::directory::application::input_columns(plan, lock, &Default::default())?;
        Some(Self {
            plan,
            lock,
            columns,
        })
    }

    fn column(&self, field: FieldUse) -> Option<&'a FieldDef> {
        self.plan
            .relations
            .get(&field.relation)?
            .fields
            .get(&field.field)
    }

    fn input_name(&self, id: InputId) -> String {
        let mut paths = self.lock.exports.active.iter();
        paths
            .find_map(|(path, &number)| path.strip_prefix("input:").filter(|_| number == id.0))
            .map_or_else(|| format!("input {}", id.0), Into::into)
    }

    fn row_field_name(&self, field: FieldUse) -> String {
        let mut relations = self.lock.relations.active.iter();
        let relation = relations.find(|&(_, &id)| id == field.relation.0);
        let relation = relation.map_or("a list", |(path, _)| path.as_str());
        let names = self.lock.fields.get(&field.relation.0);
        let name = names.and_then(|names| {
            let mut names = names.active.iter();
            names.find(|&(_, &id)| id == field.field.0)
        });
        match name {
            Some((name, _)) => format!("{relation}.{name}"),
            None => relation.into(),
        }
    }

    /// The other inputs of the same type that a creator may give a value.
    fn free(&self, input: InputId) -> Vec<String> {
        let Some(&field) = self.columns.get(&input) else {
            return vec![];
        };
        let Some(column) = self.column(field) else {
            return vec![];
        };
        let mut free: Vec<_> = self
            .columns
            .iter()
            .filter(|&(&id, &other)| {
                other.relation == field.relation
                    && other.field != field.field
                    && self.plan.inputs.get(&id).is_some_and(|i| i.wish.is_none())
                    && self.column(other).is_some_and(|c| {
                        c.ty.ty == column.ty.ty
                            && c.ty.requires_integrity.is_none()
                            && !self.guards(c.write_ceiling)
                    })
            })
            .filter_map(|(&id, _)| {
                let mut paths = self.lock.exports.active.iter();
                paths.find_map(|(path, &number)| {
                    let name = path.strip_prefix("input:")?;
                    (number == id.0).then(|| name.to_owned())
                })
            })
            .collect();
        free.sort();
        free.dedup();
        free
    }

    fn guards(&self, policy: Option<PolicyId>) -> bool {
        policy.is_some_and(|id| self.plan.policies.get(&id).is_none_or(guards_writer))
    }

    fn check(
        &self,
        policy: Option<PolicyId>,
        creator: Option<Creator<'_>>,
        place: impl FnOnce() -> Place,
    ) -> Result<Vec<IntegrityAtom>, Refused> {
        let Some(id) = policy else {
            return Ok(vec![]);
        };
        let checked = match self.plan.policies.get(&id) {
            Some(policy) => first_write(policy, creator),
            None => Err(Unproven::Writer(vec![])),
        };
        checked.map_err(|unproven| {
            let Place {
                field,
                default,
                free,
            } = place();
            let lacks = match unproven {
                Unproven::Writer(handlers) => Lack::Writer(
                    self.lock
                        .handlers
                        .active
                        .iter()
                        .filter(|&(_, &id)| handlers.iter().any(|h| h.0 == id))
                        .map(|(name, _)| name.clone())
                        .collect(),
                ),
                Unproven::Press(contract) => Lack::Press {
                    unsigned: creator
                        .filter(|c| !c.signs(&contract))
                        .map(|_| Unsigned::Older),
                    action: contract.action,
                    surface: contract.trusted_pattern,
                },
                Unproven::Owner => Lack::Owner,
            };
            Refused {
                field,
                lacks,
                default,
                free,
            }
        })
    }

    fn input(
        &self,
        input: InputId,
        creator: Option<Creator<'_>>,
    ) -> Result<Vec<IntegrityAtom>, Refused> {
        let column = self.columns.get(&input).and_then(|&f| self.column(f));
        self.check(column.and_then(|c| c.write_ceiling), creator, || Place {
            field: self.input_name(input),
            default: column.is_none_or(|c| c.default.is_some() || c.ty.optional),
            free: self.free(input),
        })
    }

    /// Checks the first rows of a list. An empty list writes no row.
    fn rows(
        &self,
        relation: RelationId,
        fields: impl Iterator<Item = FieldId>,
        creator: Option<Creator<'_>>,
    ) -> Result<(), Refused> {
        let Some(def) = self.plan.relations.get(&relation) else {
            return Ok(());
        };
        let list = || {
            let mut paths = self.lock.relations.active.iter();
            let path = paths.find(|&(_, &id)| id == relation.0);
            Place::of_a_row(path.map_or_else(|| "a list".into(), |(path, _)| path.clone()))
        };
        self.check(def.policies.authorized_writers, creator, list)?;
        self.check(def.policies.write_ceiling, creator, list)?;
        for field in fields {
            let ceiling = def.fields.get(&field).and_then(|c| c.write_ceiling);
            self.check(ceiling, creator, || {
                Place::of_a_row(self.row_field_name(FieldUse { relation, field }))
            })?;
        }
        Ok(())
    }

    /// Checks the inputs and first rows of an installation, where no handler of
    /// a pattern runs and no person confirms an action of one.
    /// `rows` has the lists that get a row, each with the fields that the caller
    /// gives a value.
    pub fn installation<'v>(
        &self,
        inputs: impl IntoIterator<Item = InputId>,
        rows: impl IntoIterator<Item = (RelationId, &'v BTreeSet<FieldId>)>,
    ) -> Result<(), Refused> {
        for input in inputs {
            self.input(input, None)?;
        }
        for (relation, fields) in rows {
            self.rows(relation, fields.iter().copied(), None)?;
        }
        Ok(())
    }

    /// Checks the values that a handler gives a new instance, and adds the
    /// evidence of the press or the writer to those that have it. `input` finds
    /// an input of the pattern by the number that the creation gives it. There is
    /// no `creator` for a pattern of another lineage: its handlers have numbers
    /// of their own, and its author chose the names of its actions.
    /// Returns the inputs that lack a certificate, as `uncertified` does.
    pub fn creation(
        &self,
        entry: &mut Staged,
        creator: Option<Creator<'_>>,
        person: &str,
        input: impl Fn(InputId) -> Option<InputId>,
        labels: &mut LabelDictionary,
    ) -> Result<Vec<String>, Refused> {
        let mut supplied = vec![];
        let Change::CreateInstance { target, .. } = &mut entry.change else {
            return Ok(vec![]);
        };
        let Value::Reference(Reference::Pattern { use_id, bindings }) = &*target.value else {
            return Ok(vec![]);
        };
        let mut certified = vec![];
        for (&number, value) in bindings {
            // An input that the pattern no longer has is refused elsewhere.
            let Some(input) = input(number) else { continue };
            if matches!(*value.value, Value::Undefined) {
                continue;
            }
            if self.plan.list_input(input).is_some()
                && let Value::Record(lists) = &*value.value
            {
                for (&relation, list) in lists {
                    let Value::Array(rows) = &*list.value else {
                        continue;
                    };
                    for row in rows.iter() {
                        let Value::Record(fields) = &*row.value else {
                            continue;
                        };
                        let written = fields
                            .iter()
                            .filter(|(_, v)| !matches!(*v.value, Value::Undefined))
                            .map(|(&id, _)| FieldId(id));
                        self.rows(RelationId(relation), written, creator)?;
                    }
                }
                continue;
            }
            let evidence = self.input(input, creator)?;
            let mut label = value.label.clone();
            if !evidence.is_empty() {
                let value = certify(value, &evidence, labels);
                let value = value.ok_or_else(|| self.unlabeled(input))?;
                label = value.label.clone();
                certified.push((number, value));
            }
            if let Ok(label) = labels.resolve(&label) {
                supplied.push((input, label.integrity().to_vec()));
            }
        }
        if !certified.is_empty() {
            let mut bindings = bindings.clone();
            bindings.extend(certified);
            let use_id = *use_id;
            let label = target.label.clone();
            *target = Datum::new(
                Value::Reference(Reference::Pattern { use_id, bindings }),
                label,
            );
        }
        Ok(self.uncertified(supplied, person))
    }

    fn unlabeled(&self, input: InputId) -> Refused {
        Refused {
            field: self.input_name(input),
            lacks: Lack::Writer(vec![]),
            default: true,
            free: vec![],
        }
    }

    /// The supplied values that lack the integrity that their fields require
    /// (`RequiresIntegrity`). Every reader is refused such a value, so the log
    /// tells the author.
    pub fn uncertified(
        &self,
        supplied: impl IntoIterator<Item = (InputId, Vec<IntegrityAtom>)>,
        person: &str,
    ) -> Vec<String> {
        let mut lines = vec![];
        for (input, integrity) in supplied {
            let policy = self
                .columns
                .get(&input)
                .and_then(|&field| self.column(field))
                .and_then(|column| column.ty.requires_integrity)
                .and_then(|id| self.plan.policies.get(&id));
            let Some(policy) = policy else { continue };
            let met = integrity_floor(&policy.integrity, person).is_ok_and(|floor| {
                integrity_satisfies_floor(&integrity, &floor, &Default::default())
            });
            if !met {
                lines.push(format!(
                    "{} requires {} and its first value lacks it",
                    self.input_name(input),
                    certificate(&policy.integrity)
                ));
            }
        }
        lines
    }
}

/// Names a required certificate for an author, without the person it is about.
fn certificate(expr: &IntegrityExpr) -> String {
    use commonfabric_core_ir::plan::{AtomParameter, atom_kind};
    match unwrap_singleton(expr) {
        IntegrityExpr::Atom { atom } => match (atom.kind, atom.parameters.as_slice()) {
            (atom_kind::POLICY_CERTIFIED, [name @ AtomParameter::Text { .. }]) => {
                let name = name.nonempty_text().unwrap_or_default();
                format!("the certificate {name:?}")
            }
            (atom_kind::REPRESENTS_PRINCIPAL, _) => "proof of whom it represents".into(),
            _ => "proof of its author".into(),
        },
        IntegrityExpr::All { terms } | IntegrityExpr::Any { terms } => {
            let terms: Vec<_> = terms.iter().map(certificate).collect();
            terms.join(" and ")
        }
        IntegrityExpr::None => "no certificate".into(),
    }
}

/// Adds evidence to a value, inside the wrapper of an optional one.
fn certify(
    value: &Datum,
    evidence: &[IntegrityAtom],
    labels: &mut LabelDictionary,
) -> Option<Datum> {
    let value = match &*value.value {
        Value::Some(inner) => {
            let inner = certify(inner, evidence, labels)?;
            Datum::new(Value::Some(inner), value.label.clone())
        }
        _ => value.clone(),
    };
    let observed = labels.resolve(&value.label).ok()?;
    let mut integrity = observed.integrity().to_vec();
    integrity.extend_from_slice(evidence);
    let label = FactoredLabel::new(
        Label {
            confidentiality: observed.confidentiality().to_vec(),
            integrity,
        },
        observed.exchange_units().to_vec(),
    );
    let label = labels.intern(label.ok()?).ok()?;
    Some(Datum::new((*value.value).clone(), label))
}

/// Tells the author on the server's log why an instance was not created. The
/// line has no value and no person.
pub(crate) fn report_refused(plan: PlanHash, refused: &Refused) {
    let plan = crate::auth::hex(&plan.0[..6]);
    crate::auth::log_error(&format!("Refused a new instance plan={plan}"), refused);
}

/// Tells the author once for each field that a first value lacks a certificate.
pub(crate) fn report_uncertified(plan: PlanHash, lines: &[String]) {
    let plan = crate::auth::hex(&plan.0[..6]);
    for line in lines {
        crate::auth::log_error(&format!("First value without evidence plan={plan}"), line);
    }
}

/// Checks an installation, which refuses with a reason, and tells the author.
pub(crate) fn check_installation(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    hash: PlanHash,
    bindings: &BTreeMap<InputId, &Binding>,
    rows: &BTreeMap<RelationId, BTreeSet<FieldId>>,
) -> Result<(), ReasonClass> {
    // Without the numbers of its fields, a pattern has no inputs to check.
    let fields = Fields::new(plan, lock).ok_or(ReasonClass::Invalid)?;
    let inputs = bindings.keys().copied();
    let rows = rows.iter().map(|(&relation, fields)| (relation, fields));
    fields.installation(inputs, rows).map_err(|refused| {
        report_refused(hash, &refused);
        ReasonClass::Policy
    })?;
    // The value of an installation has no evidence.
    let supplied = bindings.keys().map(|&input| (input, vec![]));
    report_uncertified(hash, &fields.uncertified(supplied, ""));
    Ok(())
}
