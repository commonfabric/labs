//! The plans that an earlier compiler gave for fields such as
//! `x: Writable<number | undefined>` and `x?: Writable<number | undefined>`.

use commonfabric_core_ir::plan::{ExecutablePlan, RelationSource, TypeDef, TypeId};

/// Puts `undefined` into the type of each stored field that has it in its flag and
/// whose type `chosen` accepts. The flag stays if the fields are declared with `?`.
/// Returns the number of changed fields.
pub fn wrap_fields(
    plan: &mut ExecutablePlan,
    declared: bool,
    chosen: impl Fn(&TypeDef) -> bool,
) -> usize {
    let types = &mut plan.types;
    let mut wrapped = vec![];
    for relation in plan.relations.values_mut() {
        if relation.source != RelationSource::Stored {
            continue;
        }
        for (&id, field) in relation.fields.iter_mut() {
            let value = field.ty.ty;
            if !field.ty.optional || !chosen(&types[value.0 as usize]) {
                continue;
            }
            let optional = TypeDef::Optional { value };
            let found = types.iter().position(|ty| *ty == optional);
            let at = found.unwrap_or_else(|| {
                types.push(optional);
                types.len() - 1
            });
            field.ty.ty = TypeId(at as u32);
            field.ty.optional = declared;
            wrapped.push((relation.row_type, id, field.ty.clone()));
        }
    }
    for (row, id, field) in &wrapped {
        let TypeDef::Row { fields } = &mut plan.types[row.0 as usize] else {
            panic!("{row:?}")
        };
        fields.insert(*id, field.clone());
    }
    wrapped.len()
}
