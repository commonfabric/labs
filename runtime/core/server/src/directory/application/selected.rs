//! Which rows of a relation a read of one instance gets. The relation has the
//! rows of every instance of a pattern in the space.
use commonfabric_core_ir::plan::{
    ExecutablePlan, RelationId, RuleId, RulePrincipal, RuleTrigger, Scope,
};
use commonfabric_core_store::{image::Row, schema::Value};

/// Reads a single field of a stored row.
pub(super) type Field<'a> = dyn Fn(u32) -> Option<Value> + 'a;

/// Selects a stored row by its header and single fields.
pub(super) type Wanted<'a> = dyn Fn(&Row, &Field<'_>) -> bool + 'a;

/// A missing field can rule a row out. An unreadable field must fail the read.
pub(super) fn try_wanted<E>(
    wanted: &Wanted<'_>,
    row: &Row,
    read: impl Fn(u32) -> Result<Option<Value>, E>,
) -> commonfabric_core_store::binding::Result<bool> {
    let failed = std::cell::Cell::new(false);
    let matches = wanted(row, &|id| {
        read(id).unwrap_or_else(|_| {
            failed.set(true);
            None
        })
    });
    if failed.get() {
        return Err(commonfabric_core_store::binding::Error::Format(
            "Unreadable directory row",
        ));
    }
    Ok(matches)
}

/// The instance and the person that a read is for.
pub(super) struct Selected<'a> {
    pub plan: &'a ExecutablePlan,
    pub instance: [u8; 32],
    pub principal: [u8; 32],
    /// The partition of the person's own rows.
    pub partition: u32,
}

impl Selected<'_> {
    /// Whether the read gets `row`. `owns` decides by the owner of a row that is
    /// neither an answer nor the state of a call.
    pub fn has(
        &self,
        relation: RelationId,
        owns: impl Fn(RelationId, [u8; 32]) -> bool,
        row: &Row,
        field: &Field<'_>,
    ) -> bool {
        let scope = self.plan.relations[&relation].scope;
        let rule = self.plan.rules.get(&RuleId(relation.0));
        // A private demand row has the instance owner and the full
        // issuer identity in addition to its short partition number.
        if row.partition != 0
            && commonfabric_core_verify::upgrade::fixed_response(self.plan, relation)
            && rule.is_some_and(|r| matches!(r.trigger, RuleTrigger::Demand { .. }))
        {
            return row.owner == self.instance
                && row.partition == self.partition
                && row.issuer == Some(self.principal);
        }
        let expected = match scope {
            Scope::PerSpace => 0,
            _ => self.partition,
        };
        if row.partition != expected {
            return false;
        }
        // The state of a call can belong to the row that the call is for.
        if rule.is_some_and(|r| matches!(r.principal, RulePrincipal::Writer { .. })) {
            let is = |id, value: &[u8; 32]| field(id) == Some(Value::Bytes(value.to_vec()));
            return is(0, &self.instance) && (scope == Scope::PerSpace || is(7, &self.principal));
        }
        owns(relation, row.owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directory::application::owner;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    #[test]
    fn a_missing_ownership_field_differs_from_a_failed_read() {
        let row = Row::default();
        let wanted: &Wanted<'_> = &|_, field| field(0).is_some();
        assert!(!try_wanted(wanted, &row, |_| Ok::<_, ()>(None)).unwrap());
        assert!(matches!(
            try_wanted(wanted, &row, |_| Err(())),
            Err(commonfabric_core_store::binding::Error::Format(
                "Unreadable directory row"
            ))
        ));
    }

    /// Has a list of the space, a list of each person, a call of each scope and
    /// a request.
    const PATTERN: &str = r#"
import {pattern,handler,once,fetchJson,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
interface State {shared:Default<{text:string}[],[]>; own:PerUser<Default<{note:string}[],[]>>; page:Default<number,0>; seen:PerUser<Default<number,0>>}
const add=handler<{text:string},State>(({text},s)=>{s.shared.push({text});s.own.push({note:text});});
const see=handler<{text:string},State>((_,s)=>{s.seen=1;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=add(s);
 const mark=see(s);
 const answer=fetchJson<{next:number}>({url:s.page>0?`/?page=${s.page}`:undefined});
 return {send,mark,seen:s.seen,next:answer.result?.next,own:s.own.length,shared:s.shared.length,
 all:once(send,s.page>1?{text:"all"}:undefined).pending,
 mine:once<PerUser<boolean>>(mark,s.page>1?{text:"mine"}:undefined).pending};
});"#;

    #[test]
    fn a_read_gets_the_rows_of_its_instance_and_its_person() {
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), PATTERN.into())].into(),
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
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
        let list = |name: &str| {
            let mut fields = compiled.updated_lock.fields.iter();
            let found = fields.find(|(_, f)| f.active.contains_key(name)).unwrap();
            RelationId(*found.0)
        };
        let call = |personal: bool| {
            let mut rules = plan.rules.iter();
            let found = rules.find(|(_, r)| {
                matches!(r.principal, RulePrincipal::Writer { scope, .. }
                    if (scope == Scope::PerUser) == personal)
            });
            RelationId(found.unwrap().0.0)
        };
        let request = {
            let mut rules = plan.rules.iter();
            let found = rules.find(|(_, r)| matches!(r.trigger, RuleTrigger::Demand { .. }));
            RelationId(found.unwrap().0.0)
        };

        // The two people share the short number of their partition.
        let instances = [[1; 32], [2; 32]];
        let people = [[3; 32], [4; 32]];
        const PARTITION: u32 = 7;
        let row = |owner, partition| Row {
            owner,
            partition,
            ..Row::default()
        };
        let state = |mut row: Row, instance: [u8; 32], person: [u8; 32]| {
            row.fields.insert(0, Value::Bytes(instance.to_vec()));
            row.fields.insert(7, Value::Bytes(person.to_vec()));
            row
        };
        let gets = |instance, principal, relation, row: &Row| {
            let read = Selected {
                plan: &plan,
                instance,
                principal,
                partition: PARTITION,
            };
            let owns =
                |relation, id| id == owner(instance, principal, plan.relations[&relation].scope);
            read.has(relation, owns, row, &|id| row.fields.get(&id).cloned())
        };
        for instance in instances {
            for person in people {
                let own = owner(instance, person, Scope::PerUser);
                // The state of a call that a row makes belongs to that row.
                let called = [9; 32];
                let mut answer = row(instance, PARTITION);
                answer.issuer = Some(person);
                let rows = [
                    ("shared list", list("text"), row(instance, 0), false),
                    ("own list", list("note"), row(own, PARTITION), true),
                    (
                        "shared call",
                        call(false),
                        state(row(called, 0), instance, person),
                        false,
                    ),
                    (
                        "own call",
                        call(true),
                        state(row(called, PARTITION), instance, person),
                        true,
                    ),
                    ("shared answer", request, row(instance, 0), false),
                    ("own answer", request, answer, true),
                ];
                for (name, relation, row, personal) in rows {
                    for reader in instances {
                        for principal in people {
                            let expected = reader == instance && (!personal || principal == person);
                            let got = gets(reader, principal, relation, &row);
                            assert_eq!(got, expected, "{name} of {instance:?} and {person:?}");
                        }
                    }
                }
            }
        }
    }
}
