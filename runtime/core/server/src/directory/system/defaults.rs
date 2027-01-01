//! Names in a default root refer to the entry pattern of the installed release.

use super::{HOME_ROOT, PROFILE_ROOT, PlanLock};
use commonfabric_core_exec::space_instance::PrincipalId;
use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_protocol::lifecycle::RootPurpose;
use commonfabric_core_store::schema::Value;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

enum Input {
    Creator,
    Constant(&'static str),
}

struct Root {
    lineage: LineageId,
    inputs: BTreeMap<&'static str, Input>,
}

/// The same declarations supply the signed description and the space writer.
fn roots() -> [(RootPurpose, Root); 2] {
    [
        (
            RootPurpose::Home,
            Root {
                lineage: HOME_ROOT.plan.header.lineage,
                inputs: [
                    ("owner", Input::Creator),
                    (
                        "profileRoot",
                        Input::Constant(&PROFILE_ROOT.compiled.updated_lock.lineage),
                    ),
                ]
                .into(),
            },
        ),
        (
            RootPurpose::Profile,
            Root {
                lineage: PROFILE_ROOT.plan.header.lineage,
                inputs: BTreeMap::new(),
            },
        ),
    ]
}

pub(crate) fn description(publisher: &str) -> Json {
    let mut listing = json!({});
    for (purpose, root) in roots() {
        let inputs = root
            .inputs
            .into_iter()
            .map(|(name, input)| {
                let value = match input {
                    Input::Creator => json!("creator"),
                    Input::Constant(value) => json!({"constant":value}),
                };
                (name, value)
            })
            .collect::<BTreeMap<_, _>>();
        listing[json!(purpose).as_str().expect("purpose name")] = json!({
            "source":{"space":publisher,"publisher":publisher},
            "lineage":crate::auth::hex(&root.lineage.0),
            "inputs":inputs,
        });
    }
    listing
}

/// Only the purpose travels back. Resolve names at creation, so a release
/// applied since discovery supplies its own input numbers.
pub(crate) fn bindings(
    purpose: &Value,
    lineage: LineageId,
    lock: &[u8],
    actor: PrincipalId,
) -> Option<BTreeMap<u32, Value>> {
    let (_, root) = roots()
        .into_iter()
        .find(|(name, root)| root.lineage == lineage && *purpose == Value::Enum(*name as u32))?;
    let lock = PlanLock::parse(std::str::from_utf8(lock).ok()?).ok()?;
    root.bind(&lock, actor)
}

impl Root {
    fn bind(&self, lock: &PlanLock, actor: PrincipalId) -> Option<BTreeMap<u32, Value>> {
        let mut fields = BTreeMap::new();
        for (&name, input) in &self.inputs {
            let (id, value) = match input {
                Input::Creator => (lock.principal_input(name)?, crate::auth::did(&actor.0)),
                Input::Constant(value) => {
                    // A space can still follow a release from before a new
                    // input was introduced. It has no place for that constant.
                    let Some(id) = lock.entry_input(name) else {
                        continue;
                    };
                    (id, (*value).to_owned())
                }
            };
            fields.insert(id, Value::text(&value.as_str().into()));
        }
        Some(fields)
    }
}

#[test]
fn the_creator_input_can_have_another_name() {
    let pattern = super::Pattern::compile(
        &[(
            "main.tsx",
            r#"import {pattern,type PatternState,type Principal} from "@commonfabric/pattern-language";
export const Desk=pattern((s:PatternState<{resident:Principal;title:string}>)=>({title:s.title}));"#,
        )],
        None,
        BTreeMap::new(),
    );
    let lock = &pattern.compiled.updated_lock;
    let mut root = Root {
        lineage: pattern.plan.header.lineage,
        inputs: [
            ("resident", Input::Creator),
            ("title", Input::Constant("Welcome")),
        ]
        .into(),
    };
    let actor = PrincipalId([42; 32]);
    assert_eq!(
        root.bind(lock, actor).unwrap(),
        [
            (
                lock.entry_input("resident").unwrap(),
                Value::text(&crate::auth::did(&actor.0).as_str().into())
            ),
            (
                lock.entry_input("title").unwrap(),
                Value::text(&"Welcome".into())
            ),
        ]
        .into()
    );
    let mut ambiguous = lock.clone();
    ambiguous
        .exports
        .active
        .insert("input:entry#Another.title".into(), 42);
    assert_eq!(ambiguous.entry_input("title"), None);
    root.inputs.insert("title", Input::Creator);
    assert!(root.bind(lock, actor).is_none());
}

#[test]
fn the_declaration_selects_one_lineage_and_its_installed_inputs() {
    let actor = PrincipalId([3; 32]);
    let home = &HOME_ROOT.compiled.updated_lock;
    let profile = &PROFILE_ROOT.compiled.updated_lock;
    let home_lock = home.to_json().unwrap();
    let profile_lock = profile.to_json().unwrap();
    let signed = description(&crate::auth::did(&actor.0));
    assert_eq!(
        signed[json!(RootPurpose::Home).as_str().unwrap()]["inputs"]["owner"],
        "creator"
    );
    assert_eq!(
        signed[json!(RootPurpose::Home).as_str().unwrap()]["inputs"]["profileRoot"]["constant"],
        profile.lineage
    );
    assert_eq!(signed["profile"]["inputs"], json!({}));
    let resolve = |purpose, lineage, lock: &str| {
        bindings(&Value::Enum(purpose), lineage, lock.as_bytes(), actor)
    };
    let bound = resolve(0, HOME_ROOT.plan.header.lineage, &home_lock).unwrap();
    assert_eq!(
        bound[&home.principal_input("owner").unwrap()],
        Value::text(&crate::auth::did(&actor.0).as_str().into())
    );
    assert_eq!(
        bound[&home.entry_input("profileRoot").unwrap()],
        Value::text(&profile.lineage.as_str().into())
    );
    assert!(
        resolve(1, PROFILE_ROOT.plan.header.lineage, &profile_lock)
            .unwrap()
            .is_empty()
    );
    assert!(resolve(0, PROFILE_ROOT.plan.header.lineage, &profile_lock).is_none());
    assert!(resolve(1, HOME_ROOT.plan.header.lineage, &home_lock).is_none());
}
