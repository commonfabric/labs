//! Binds a verified shell gesture to one invocation and its exact write target.

use super::{Session, ir};
use crate::{Datum, Reference, RowKey, Value};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_kernel::trusted::{self, Refusal, Request, SessionCrypto, Transaction};

/// Host snapshot for the reviewed action. The template commits to the
/// handler and the ordered tuple, independently of the plan hash.
pub struct ReviewTarget {
    pub plan: ir::PlanHash,
    pub handler: ir::HandlerId,
    pub instance: [u8; 32],
    pub row: RowKey,
    pub contract: ir::UiContract,
    pub ingress: u64,
}

/// The mounted template and the row it shows. Its item can be a projection
/// of a different row from the singleton the handler will write.
pub struct TemplateTarget {
    pub plan: ir::PlanHash,
    pub handler: ir::HandlerId,
    pub ingress: u64,
    pub instance: [u8; 32],
    pub template: [u8; 32],
    pub node: u32,
    pub owner: [u8; 32],
    pub contract: ir::UiContract,
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(result, "{b:02x}").unwrap();
    }
    result
}

/// The browser signs the ECMAScript string of each displayed scalar.
/// An absent value or an object cannot stand in for a displayed string.
pub fn disclosure_text(plan: &ir::ExecutablePlan, ty: ir::TypeId, datum: &Datum) -> Option<String> {
    use commonfabric_core_oplib::{Fuel, numeric};
    let shown = crate::render::displayed(plan, ty, datum)?;
    let mut value = &shown;
    while let Value::Some(inner) = &*value.value {
        value = inner;
    }
    match &*value.value {
        Value::Text(v) | Value::Principal(v) => String::from_utf16(&v.to_utf16()).ok(),
        Value::Number(n) => {
            let v = numeric::to_decimal(f64::from_bits(n.bits()), &mut Fuel::new(8)).ok()?;
            String::from_utf16(&v.to_utf16()).ok()
        }
        Value::Int(v) => Some(v.to_string()),
        Value::Bool(v) => Some(v.to_string()),
        _ => None,
    }
}

impl ReviewTarget {
    /// A reference review names one occurrence and one disclosed destination.
    pub fn reference_binding(
        relation: ir::RelationId,
        event: &Datum,
    ) -> Result<(RowKey, Id), Refusal> {
        let Value::Record(fields) = &*event.value else {
            return Err(Refusal::Binding);
        };
        let mut owner = None;
        let mut destination = None;
        for value in fields.values() {
            match &*value.value {
                Value::Reference(Reference::Row(row))
                    if row.relation == relation && owner.is_none() =>
                {
                    owner = Some(row.clone())
                }
                Value::Reference(Reference::Handle(id)) if destination.is_none() => {
                    destination = Some(*id)
                }
                _ => return Err(Refusal::Binding),
            }
        }
        Ok((
            owner.ok_or(Refusal::Target)?,
            destination.ok_or(Refusal::Binding)?,
        ))
    }

    /// Resolves direct writes and writable parameters against the installed
    /// input bindings. One review can cover several fields of one row.
    pub fn resolve(
        plan: &ir::ExecutablePlan,
        handler: ir::HandlerId,
        mut binding: impl FnMut(ir::InputId) -> Option<ir::FieldUse>,
    ) -> Result<Option<(ir::RelationId, ir::UiContract)>, Refusal> {
        let definition = plan.handlers.get(&handler).ok_or(Refusal::Target)?;
        if let Some(policy) = plan.interface.trusted_actions.get(&handler) {
            let contract = plan.policies[policy]
                .condition(ir::atom_kind::UI_ACTION)
                .and_then(|atom| atom.ui_contract())
                .ok_or(Refusal::Binding)?;
            let ir::TypeDef::Row { fields } = &plan.types[definition.argument_row_type.0 as usize]
            else {
                return Err(Refusal::Binding);
            };
            let mut targets =
                fields
                    .values()
                    .filter_map(|field| match plan.types[field.ty.0 as usize] {
                        ir::TypeDef::Reference {
                            kind: ir::RefKind::RowRef { row_type },
                        } => Some(row_type),
                        _ => None,
                    });
            let row = targets.next().ok_or(Refusal::Target)?;
            let mut owners = plan.relations.iter().filter(|(_, rel)| rel.row_type == row);
            let (&relation, _) = owners.next().ok_or(Refusal::Target)?;
            if owners.next().is_some() || targets.next().is_some() {
                return Err(Refusal::Target);
            }
            return Ok(Some((relation, contract)));
        }
        let mut writes = definition.effects.writes.clone();
        for (parameter, fields) in &definition.effects.writes_through_parameters {
            let field = definition
                .state
                .get(parameter)
                .and_then(|id| binding(*id))
                .ok_or(Refusal::Binding)?;
            if !fields.contains(&field.field) {
                return Err(Refusal::Binding);
            }
            writes.insert(field);
        }
        let mut target = None;
        for field in &writes {
            let column = &plan.relations[&field.relation].fields[&field.field];
            let Some(action) = column
                .write_ceiling
                .and_then(|id| plan.policies[&id].condition(ir::atom_kind::UI_ACTION))
            else {
                continue;
            };
            let contract = action.ui_contract().ok_or(Refusal::Binding)?;
            let current = (field.relation, contract);
            if target.as_ref().is_some_and(|prior| *prior != current) {
                return Err(Refusal::Target);
            }
            target = Some(current);
        }
        Ok(target)
    }

    /// Binds a singleton write to the installed input row or, for a fixed
    /// write without an input, the only admitted row of its relation.
    pub fn resolve_row(
        plan: &ir::ExecutablePlan,
        handler: ir::HandlerId,
        world: &crate::World,
    ) -> Result<Option<(RowKey, ir::UiContract)>, Refusal> {
        let Some((relation, contract)) = Self::resolve(plan, handler, |input| {
            let (key, field) = world.inputs.get(&input)?;
            Some(ir::FieldUse {
                relation: key.relation,
                field: *field,
            })
        })?
        else {
            return Ok(None);
        };
        // Only a reviewed event supplies an occurrence and destination.
        // A singleton input cannot substitute for the reference argument.
        if let Some(&policy) = plan.interface.trusted_actions.get(&handler) {
            let event = world
                .reviewed_events
                .get(&(handler, policy))
                .ok_or(Refusal::Missing)?;
            let (row, _) = Self::reference_binding(relation, event)?;
            if !world.rows.contains_key(&row) {
                return Err(Refusal::Target);
            }
            return Ok(Some((row, contract)));
        }
        let mut keys = world
            .inputs
            .values()
            .map(|(key, _)| key)
            .filter(|key| key.relation == relation);
        let row = if let Some(row) = keys.next() {
            if keys.any(|other| other != row) || !world.rows.contains_key(row) {
                return Err(Refusal::Target);
            }
            row
        } else {
            // Fixed writes can name a relation without a captured input.
            let mut rows = world
                .rows
                .range(RowKey::start(relation)..)
                .take_while(|(key, _)| key.relation == relation);
            let (row, _) = rows.next().ok_or(Refusal::Target)?;
            if rows.next().is_some() {
                return Err(Refusal::Target);
            }
            row
        };
        Ok(Some((row.clone(), contract)))
    }

    pub fn template_hash(handler: ir::HandlerId, contract: &ir::UiContract) -> String {
        let mut bytes = b"cf-ui-action\0".to_vec();
        bytes.extend(handler.0.to_le_bytes());
        for name in [&contract.action, &contract.trusted_pattern]
            .into_iter()
            .chain(&contract.required_event_integrity)
        {
            bytes.extend((name.len() as u64).to_le_bytes());
            bytes.extend(name.as_bytes());
        }
        hex(&content_hash(&bytes))
    }
}

impl Session {
    /// The transaction reserves the nonce for this ingress and must persist
    /// its claim atomically with the event. Only this path installs evidence.
    pub fn verify_review(
        &mut self,
        crypto: &impl SessionCrypto,
        tx: &mut impl Transaction,
        request: Request<'_>,
        target: ReviewTarget,
    ) -> Result<(), Refusal> {
        self.review = None;
        self.template_review = None;
        if request.session != hex(&self.trust_context) || self.trust_context.is_empty() {
            return Err(Refusal::Session);
        }
        let signed = request.gesture.ok_or(Refusal::Missing)?;
        let evidence = crypto.decode(&signed.payload).ok_or(Refusal::Missing)?;
        if evidence.plan_hash != hex(&target.plan.0)
            || evidence.action_node != target.contract.action
            || evidence.template_hash
                != ReviewTarget::template_hash(target.handler, &target.contract)
            || evidence.instance != hex(&target.instance)
            || evidence.owning_row != hex(target.row.id.as_bytes())
        {
            return Err(Refusal::Target);
        }
        trusted::commit(crypto, tx, request)?;
        self.review = Some(target.into());
        Ok(())
    }

    /// Verifies a template challenge for exactly one admitted event.
    pub fn verify_template(
        &mut self,
        crypto: &impl SessionCrypto,
        tx: &mut impl Transaction,
        request: Request<'_>,
        target: TemplateTarget,
        field: Option<ReviewTarget>,
    ) -> Result<(), Refusal> {
        self.template_review = None;
        self.review = None;
        let evidence = crypto
            .decode(&request.gesture.ok_or(Refusal::Missing)?.payload)
            .ok_or(Refusal::Missing)?;
        if evidence.plan_hash != hex(&target.plan.0)
            || evidence.instance != hex(&target.instance)
            || evidence.template_hash != hex(&target.template)
            || evidence.action_node != target.node.to_string()
            || evidence.owning_row != hex(&target.owner)
            || field.as_ref().is_some_and(|f| {
                (f.plan, f.handler, f.ingress) != (target.plan, target.handler, target.ingress)
                    || f.instance != target.instance
                    || f.contract != target.contract
            })
            || request.session != hex(&self.trust_context)
            || self.trust_context.is_empty()
        {
            return Err(Refusal::Target);
        }
        trusted::commit(crypto, tx, request)?;
        self.review = field.map(Into::into);
        self.template_review = Some((
            target.plan,
            target.handler,
            target.ingress,
            target.contract.into(),
        ));
        Ok(())
    }

    pub(crate) fn permits_template(
        &self,
        plan: ir::PlanHash,
        handler: ir::HandlerId,
        ingress: u64,
        contract: &ir::UiContract,
    ) -> bool {
        self.template_review.as_ref().is_some_and(|(p, h, i, c)| {
            (*p, *h, *i) == (plan, handler, ingress) && c.as_ref() == contract
        })
    }

    pub(crate) fn reviewed(
        &self,
        plan: ir::PlanHash,
        handler: Option<ir::HandlerId>,
        ingress: u64,
        row: &RowKey,
        contract: &ir::UiContract,
    ) -> bool {
        self.review.as_ref().is_some_and(|r| {
            r.plan == plan
                && Some(r.handler) == handler
                && r.ingress == ingress
                && &r.row == row
                && &r.contract == contract
        })
    }
}

/// The run of a handler that gives a new instance its first values.
#[derive(Clone, Copy)]
pub struct Creator<'a> {
    pub session: &'a Session,
    pub plan: ir::PlanHash,
    pub handler: ir::HandlerId,
    pub ingress: u64,

    /// The definition of `plan`.
    pub source: &'a ir::ExecutablePlan,
}

impl Creator<'_> {
    /// Whether the plan asks for this press at the handler. The page signs no
    /// other.
    pub fn signs(&self, contract: &ir::UiContract) -> bool {
        let fields = self.source.field_actions(self.handler);
        self.source
            .template_actions(self.handler)
            .chain(fields.filter_map(ir::PolicyAtom::ui_contract))
            .any(|asked| &asked == contract)
    }
}

/// What a supplied first value lacks that its field declares.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Unproven {
    /// None of the handlers that may write the field supplied the value.
    Writer(Vec<ir::HandlerId>),

    /// No person confirmed the action.
    Press(ir::UiContract),

    /// The person is not the one that the field names.
    Owner,
}

/// Whether a field names its writers or needs a confirmed press.
pub fn guards_writer(policy: &ir::PolicyDef) -> bool {
    policy.condition(ir::atom_kind::UI_ACTION).is_some()
        || policy.authorized_writers.as_ref().is_some_and(|writers| {
            let mut atoms = writers.clauses.iter().flat_map(|c| &c.alternatives);
            atoms.any(|atom| atom.writer().is_some())
        })
}

/// Checks a value that a handler or a caller supplies for a field while it
/// creates an instance, and returns the evidence that the conditions give it.
/// Such a value is an ordinary write of the field (§8.15.4). The default that the
/// new pattern declares is not one, so the caller leaves it out. An installation
/// has no `creator`, because no handler of a pattern runs.
///
/// A field that declares only the integrity of its values (`RequiresIntegrity`)
/// is not refused here. §8.12.4.1 and §8.15.4 ask for that check too. It is open.
// SPEC-PENDING https://github.com/commonfabric/specs/pull/176
pub fn first_write(
    policy: &ir::PolicyDef,
    creator: Option<Creator<'_>>,
) -> Result<Vec<IntegrityAtom>, Unproven> {
    if !guards_writer(policy) {
        return Ok(vec![]);
    }
    let confirmed = |contract: &ir::UiContract| {
        creator.is_some_and(|c| {
            c.session
                .permits_template(c.plan, c.handler, c.ingress, contract)
        })
    };
    let clauses = policy.authorized_writers.iter().flat_map(|w| &w.clauses);
    for clause in clauses {
        let writers: Vec<_> = clause
            .alternatives
            .iter()
            .filter_map(ir::PolicyAtom::writer)
            .collect();
        // The other clauses are the conditions below.
        if writers.is_empty() {
            continue;
        }
        let named = |id| creator.is_some_and(|c| c.handler == id);
        let mut unconfirmed = None;
        let written = writers.iter().any(|(id, contract)| {
            let Some(contract) = contract else {
                return named(*id);
            };
            let confirmed = named(*id) && confirmed(contract);
            if !confirmed && (named(*id) || writers.len() == 1) {
                unconfirmed = Some(contract.clone());
            }
            confirmed
        });
        if !written {
            return Err(unconfirmed.map_or_else(
                || Unproven::Writer(writers.iter().map(|(id, _)| *id).collect()),
                Unproven::Press,
            ));
        }
    }
    let mut evidence = vec![];
    if let Some(action) = policy.condition(ir::atom_kind::UI_ACTION) {
        // A condition that the runtime cannot read admits nobody.
        let contract = action.ui_contract().ok_or(Unproven::Writer(vec![]))?;
        if !confirmed(&contract) {
            return Err(Unproven::Press(contract));
        }
        evidence.extend(contract.required_event_integrity);
    }
    if let Some(owner) = policy.condition(ir::atom_kind::OWNER_PRINCIPAL) {
        // The person who creates the instance owns it.
        let owns = creator.is_some_and(|c| {
            let Value::Principal(person) = &*c.session.principal.value else {
                return false;
            };
            match owner.parameters.as_slice() {
                [ir::AtomParameter::Principal { value }] => value == person,
                [
                    ir::AtomParameter::Context {
                        value: ir::ContextValue::Principal,
                    },
                ] => true,
                _ => false,
            }
        });
        if !owns {
            return Err(Unproven::Owner);
        }
    }
    if let Some(add) = policy.condition(ir::atom_kind::ADD_INTEGRITY) {
        let certifications = add
            .parameters
            .first()
            .and_then(ir::AtomParameter::certifications);
        evidence.extend(certifications.ok_or(Unproven::Writer(vec![]))?);
    }
    Ok(evidence
        .into_iter()
        .map(|policy_id| IntegrityAtom::PolicyCertified {
            policy_id,
            enforcer: None,
        })
        .collect())
}
