//! Finds the instances that a value names.

use commonfabric_core_ir::{
    identity::Id,
    plan::{ExecutablePlan, FieldId, InterfaceId, RefKind, TypeDef, TypeId},
};

use crate::{Datum, Reference, Refusal, Value};

/// Visits instance handles with the interface from their declared slot.
pub fn visit_handles(
    plan: &ExecutablePlan,
    ty: TypeId,
    datum: &Datum,
    visit: &mut impl FnMut(Id, InterfaceId),
) -> Result<(), Refusal> {
    let schema = plan.types.get(ty.0 as usize).ok_or(Refusal::InvalidInput)?;
    let mut child = |ty, item: &Datum| visit_handles(plan, ty, item, visit);
    match (schema, &*datum.value) {
        (
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            },
            Value::Reference(Reference::Handle(id)),
        ) => visit(*id, *interface),
        (TypeDef::Row { fields }, Value::Record(items)) => {
            for (&id, item) in items {
                child(
                    fields.get(&FieldId(id)).ok_or(Refusal::InvalidInput)?.ty,
                    item,
                )?;
            }
        }
        (TypeDef::Record { fields }, Value::Record(items)) => {
            for (id, item) in items {
                child(fields.get(id).ok_or(Refusal::InvalidInput)?.ty, item)?;
            }
        }
        (TypeDef::Array { element }, Value::Array(items))
        | (TypeDef::Set { element }, Value::Set(items)) => {
            for item in items {
                child(*element, item)?;
            }
        }
        (TypeDef::Map { key, value }, Value::Map(items)) => {
            for (k, v) in items {
                child(*key, k)?;
                child(*value, v)?;
            }
        }
        (TypeDef::Optional { value } | TypeDef::Available { value }, Value::Some(item)) => {
            child(*value, item)?
        }
        (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
            child(*cases.get(tag).ok_or(Refusal::InvalidInput)?, payload)?
        }
        // The value of an optional field has a wrapper, and its type has none.
        (_, Value::Some(item)) => child(ty, item)?,
        _ => {}
    }
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::plan::decode_executable;
    use commonfabric_core_kernel::LabelDictionary;

    use super::*;

    #[test]
    fn finds_the_instance_in_an_optional_field_of_a_row() {
        let source = r#"
import { type Default, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Card { title: string }
interface State { lines: Default<{ card?: InstanceRef<Card> }[], []> }
export default pattern((s: PatternState<State>) => ({
  [UI]: <p>{s.lines.map((line) => <i>{line.card?.title ?? ""}</i>)}</p>,
}));"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let fields = plan.relations.values().flat_map(|r| r.fields.values());
        let field = fields.map(|field| &field.ty).find(|ty| ty.optional);
        let public = LabelDictionary::new().public();
        let id = Id::from_bytes([7; 32]);
        let handle = Datum::new(Value::Reference(Reference::Handle(id)), public.clone());
        let wrapped = Datum::new(Value::Some(handle.clone()), public);
        for value in [handle, wrapped] {
            let mut found = vec![];
            visit_handles(&plan, field.unwrap().ty, &value, &mut |id, _| {
                found.push(id)
            })
            .unwrap();
            assert_eq!(found, [id]);
        }
    }
}
