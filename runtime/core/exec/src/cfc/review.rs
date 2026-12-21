//! Binds a verified shell gesture to one invocation and its exact write target.

use super::{Session, ir};
use crate::RowKey;
use commonfabric_core_ir::bundle::content_hash;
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

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(result, "{b:02x}").unwrap();
    }
    result
}

impl ReviewTarget {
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
        target: (ir::PlanHash, ir::HandlerId, u64),
        contract: &ir::UiContract,
        field: Option<ReviewTarget>,
    ) -> Result<(), Refusal> {
        self.template_review = None;
        self.review = None;
        let evidence = crypto
            .decode(&request.gesture.ok_or(Refusal::Missing)?.payload)
            .ok_or(Refusal::Missing)?;
        if evidence.plan_hash != hex(&target.0.0)
            || field.as_ref().is_some_and(|f| {
                (f.plan, f.handler, f.ingress) != target
                    || evidence.instance != hex(&f.instance)
                    || &f.contract != contract
            })
            || request.session != hex(&self.trust_context)
            || self.trust_context.is_empty()
        {
            return Err(Refusal::Target);
        }
        trusted::commit(crypto, tx, request)?;
        self.review = field.map(Into::into);
        self.template_review = Some((target.0, target.1, target.2, contract.clone().into()));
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
