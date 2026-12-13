//! The constant verbRoles output maps structural record slots to export names.

use super::{Role, name};
use commonfabric_core_exec::{
    Value, World,
    client::{BrowserPolicy, BrowserSession},
    eval::Evaluator,
};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use std::collections::BTreeMap;

/// The compiler assigns structural record fields in lexical order. Only a
/// complete, input-independent declaration can grant a lower minimum role.
pub(crate) fn verb_roles(plan: &ExecutablePlan) -> Option<BTreeMap<VerbId, Role>> {
    let mut declarations = plan
        .interface
        .outputs
        .iter()
        .filter(|(_, out)| out.name.current == Text::from("verbRoles"));
    let Some((&view, _)) = declarations.next() else {
        return Some(Default::default());
    };
    let query = plan.views.get(&view)?.query;
    let def = plan.queries.get(&query)?;
    if declarations.next().is_some()
        || def.viewer_dependent
        || !def.parameters.is_empty()
        || def
            .inputs
            .iter()
            .any(|i| !matches!(i, ViewInput::PolicyPosition))
    {
        return None;
    }
    let verified = commonfabric_core_verify::verify_plan(plan).ok()?;
    let mut labels = LabelDictionary::new();
    let (session, _) = BrowserPolicy::default()
        .session(
            &BrowserSession {
                id: vec![],
                principal: String::new(),
            },
            0,
            &labels,
        )
        .ok()?;
    let output = Evaluator::new(
        &verified,
        &World::default(),
        &session,
        &SpaceIdentity::new(&[0; 32]),
        &Default::default(),
        &Default::default(),
    )
    .query(query, &[], &mut labels, 1_000_000, &mut Default::default())
    .ok()?;
    let [row] = output.rows.as_slice() else {
        return None;
    };
    let Value::Record(fields) = &*row.record.value else {
        return None;
    };
    let [record] = fields.values().collect::<Vec<_>>()[..] else {
        return None;
    };
    let Value::Record(roles) = &*record.value else {
        return None;
    };
    let mut verbs = plan.interface.verbs.iter().collect::<Vec<_>>();
    verbs.sort_by_key(|(_, v)| v.name.current.to_utf16());
    if roles.len() != verbs.len() {
        return None;
    }
    verbs
        .into_iter()
        .enumerate()
        .map(|(index, (&id, _))| {
            let Value::Text(text) = &*roles.get(&(index as u32))?.value else {
                return None;
            };
            Some((
                id,
                match name(text)?.as_str() {
                    "owner" => Role::Owner,
                    "writer" => Role::Writer,
                    "sender" => Role::Sender,
                    "reader" => Role::Reader,
                    _ => return None,
                },
            ))
        })
        .collect()
}

pub(crate) fn role_name(required: Role) -> &'static str {
    match required {
        Role::Owner => "owner",
        Role::Writer => "writer",
        Role::Sender => "sender",
        Role::Reader => "reader",
    }
}
