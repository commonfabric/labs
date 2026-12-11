//! Installs and serves a field-bound scalar observation under a durable label.

use commonfabric_core_engine::observation::CompiledObservation;
use commonfabric_core_ir::function::{FunctionId, Type, Value};
use commonfabric_core_kernel::{Atom, Label, can_access, can_write, make_principal};
use commonfabric_core_reference::Labeled;
use commonfabric_core_store::labels::{self, Dictionary, LabelId};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Change, Program, Session, Turn, row_storage};
use crate::{Event, Failure, Result};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Declaration {
    relation: String,
    field: String,
    verb: String,
    argument: String,
    output: String,
    module: Vec<u8>,
    entry: u16,
}

pub(super) struct Observation {
    binding: Declaration,
    compiled: CompiledObservation,
}

impl Declaration {
    pub(super) fn verify(&self, program: &Program) -> Result<Observation> {
        let unsupported = || Failure::new(422, "Unsupported scalar observation binding");
        if !program.private_space
            || program.predict
            || !program.layouts.is_empty()
            || !program.child_bindings.is_empty()
            || self.module.len() > 64 * 1024
            || ![
                &self.relation,
                &self.field,
                &self.verb,
                &self.argument,
                &self.output,
            ]
            .into_iter()
            .all(|name| {
                !name.is_empty()
                    && name.len() <= 64
                    && name.as_str() != "__proto__"
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        {
            return Err(unsupported());
        }
        // This slice admits only a direct public Boolean assignment into one
        // actor-keyed field. The declared public fallback contains no row read.
        let tables = json!({ (&self.relation): {
            "fields": { (&self.field): "boolean" }, "write": "self", "read": "self"
        }});
        let events = json!({ (&self.verb): [{
            "op": "put", "table": self.relation, "key": { "$": "actor" },
            "fields": { (&self.field): { "$": "arg", "name": self.argument } }
        }] });
        let view = json!({ (&self.output): { "kind": "withheld" } });
        if program.plan["tables"] != tables
            || program.plan["initial"] != json!({})
            || program.plan["events"] != events
            || program.plan["view"] != view
        {
            return Err(unsupported());
        }
        let compiled = CompiledObservation::compile(&self.module, FunctionId(self.entry))
            .map_err(|_| unsupported())?;
        if !compiled.has_signature(&[Type::Bool], Type::Bool) {
            return Err(unsupported());
        }
        Ok(Observation {
            binding: self.clone(),
            compiled,
        })
    }
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_scalar_observation(
            workload TEXT PRIMARY KEY, owner TEXT NOT NULL
         ) STRICT, WITHOUT ROWID",
    )?;
    Ok(())
}

pub(super) fn owner(db: &Connection, workload: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT owner FROM crr_scalar_observation WHERE workload=?",
            [workload],
            |row| row.get(0),
        )
        .optional()?)
}

fn label(owner: &str) -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(owner.to_owned())]],
        integrity: Vec::new(),
    }
}

impl Observation {
    fn policy_name(&self) -> String {
        format!("{}.{}", self.binding.relation, self.binding.field)
    }

    pub(super) fn bind(&self, tx: &Transaction<'_>, workload: &str, owner: &str) -> Result<()> {
        if super::session_role::lookup_actor(tx, owner)?
            .is_none_or(|session| session.require_writer().is_err())
        {
            return Err(Failure::new(
                422,
                "The observation requires an existing writer",
            ));
        }
        let policy = labels::intern(tx, workload, &label(owner)).map_err(Failure::internal)?;
        labels::declare_policy(tx, workload, &self.policy_name(), &policy)
            .map_err(Failure::internal)?;
        tx.execute(
            "INSERT INTO crr_scalar_observation VALUES(?,?)",
            params![workload, owner],
        )?;
        Ok(())
    }

    fn field_policy(&self, tx: &Transaction<'_>, workload: &str, owner: &str) -> Result<Label> {
        let (conf, integrity) = tx.query_row(
            "SELECT confidentiality,integrity FROM crr_declared_policy WHERE space=? AND name=?",
            params![workload, self.policy_name()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let policy = Dictionary::load(tx, workload)
            .and_then(|dictionary| {
                dictionary.resolve(&LabelId::from_stored(workload, conf, integrity))
            })
            .map_err(Failure::internal)?;
        if policy != label(owner) {
            return Err(Failure::new(
                409,
                "The stored observation field policy differs",
            ));
        }
        Ok(policy)
    }

    pub(super) fn admit(&self, tx: &Transaction<'_>, event: &Event, actor: &Session) -> Result<()> {
        let owner = owner(tx, &event.workload)?
            .ok_or_else(|| Failure::new(409, "The observation has no owner binding"))?;
        if owner != actor.id || event.action != self.binding.verb || event.instance.is_some() {
            return Err(Failure::new(
                403,
                "The observation field is not writable by this session",
            ));
        }
        if event.args.as_object().is_none_or(|args| {
            args.len() != 1
                || args
                    .get(&self.binding.argument)
                    .is_none_or(|value| !value.is_boolean())
        }) {
            return Err(Failure::new(422, "Expected one Boolean observation input"));
        }
        // The verified verb assigns only its public Boolean argument.
        if !can_write(
            &Label::default(),
            &self.field_policy(tx, &event.workload, &owner)?,
        ) {
            return Err(Failure::new(
                403,
                "The input does not flow to the observation field policy",
            ));
        }
        Ok(())
    }

    pub(super) fn read(
        &self,
        tx: &Transaction<'_>,
        workload: &str,
        actor: &Session,
    ) -> Result<(Change, Turn)> {
        let owner = owner(tx, workload)?
            .ok_or_else(|| Failure::new(409, "The observation has no owner binding"))?;
        let policy = self.field_policy(tx, workload, &owner)?;
        let stored = row_storage::seek(tx, workload, &owner, &self.binding.relation, &owner)?;
        let value = stored
            .as_ref()
            .map(|row| {
                row.get(&self.binding.field)
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| Failure::new(500, "Invalid stored observation input"))
            })
            .transpose()?;
        let facts = [Atom::User(actor.id.clone())];
        let now = (super::view_clock::host_millis()? / 1_000)
            .try_into()
            .map_err(Failure::internal)?;
        let principal = make_principal(now, &facts);
        let delivered = self
            .compiled
            .run_for(
                &[Labeled {
                    value: Value::Bool(value.unwrap_or(false)),
                    label: policy.confidentiality.clone(),
                }],
                64,
                &principal,
            )
            .map_err(|_| Failure::new(500, "The scalar observation could not run"))?;
        // Row presence and position depend on the field even if the scalar
        // function returns a literal without reading its argument.
        let (revision, output) = if can_access(&principal, &policy) {
            let revision: i64 = tx.query_row(
                "SELECT revision FROM spaces WHERE workload=? AND scope=?",
                params![workload, owner],
                |row| row.get(0),
            )?;
            let output = match (value, delivered.result) {
                (None, _) => json!({"kind":"empty"}),
                (Some(_), Ok(Ok(Value::Bool(value)))) => json!({"kind":"value","value":value}),
                _ => json!({"kind":"withheld"}),
            };
            (revision, output)
        } else {
            (0, json!({"kind":"withheld"}))
        };
        Ok((
            Change {
                workload: workload.to_owned(),
                scope: actor.id.clone(),
            },
            Turn {
                status: 200,
                change: None,
                reply: json!({"ok":true,"revision":revision,"view":{ (&self.binding.output): output },"actor":actor}),
            },
        ))
    }
}
