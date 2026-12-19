//! Runs a browser review in one native transaction per process. The test
//! harness supplies the authenticated session and server snapshot on stdin.

use std::{io, path::PathBuf};

use commonfabric_core_kernel::{Atom, trusted::*};
use commonfabric_core_store::{
    binding::Store,
    labels::{Grant, LabelStore, LabelWriteTx},
};
use commonfabric_row_review::{Handler, commit_review};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

struct Example<'a> {
    session: &'a str,
    scenario: &'a str,
    result: Value,
}

impl Handler for Example<'_> {
    fn current(&self, _: &LabelWriteTx<'_, '_>, record: &NonceRecord) -> Option<ReviewState> {
        let mut row = Values::from([
            ("amount".into(), "10".into()),
            ("sibling".into(), "before".into()),
        ]);
        match self.scenario {
            "stale" => row.insert("amount".into(), "12".into()),
            "sibling" => row.insert("sibling".into(), "after".into()),
            _ => None,
        };
        Some(ReviewState {
            plan_hash: "plan".into(),
            template_hash: "template".into(),
            action_node: "Approve".into(),
            positions: Positions::from([("space".into(), 5)]),
            disclosed_bindings: Values::from([("amount".into(), row["amount"].clone())]),
            inputs: ["note".into()].into(),
            arguments: [
                ("total".into(), Binding::Disclosed("amount".into())),
                ("memo".into(), Binding::Input("note".into())),
            ]
            .into(),
            endorsements: if self.scenario == "unendorsed" {
                Default::default()
            } else {
                [record.plan_hash.clone()].into()
            },
            requires_presence: self.scenario == "presence",
            purpose: "approve".into(),
            write_position: 6,
        })
    }

    fn authorize(&self, _: &LabelWriteTx<'_, '_>, action: &Action<'_>, _: &ReviewState) -> bool {
        self.scenario != "revoked"
            && action.entity == "first"
            && action.position == 6
            && action.purpose == "approve"
    }

    fn apply(&mut self, tx: &mut LabelWriteTx<'_, '_>, action: &Action<'_>) -> Result<(), Refusal> {
        let id = Sha256::digest(action.intent_id).into();
        if self.scenario == "rollback" {
            return Err(Refusal::Commit);
        }
        tx.record_grant(Grant {
            id,
            resource: Sha256::digest(action.entity).into(),
            grantee: Atom::User(self.session.into()),
            kind: action.purpose.into(),
            deadline: None,
        })
        .map_err(|_| Refusal::Commit)?;
        self.result = json!(action);
        Ok(())
    }
}

fn main() {
    let path = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let input: Value = serde_json::from_reader(io::stdin()).unwrap();
    let server = &input["server"];
    let scenario = server["scenario"].as_str().unwrap();
    let record: NonceRecord = serde_json::from_value(server["record"].clone()).unwrap();
    let key = record.principal_key;
    let gesture = serde_json::from_value(input["event"]["gesture"].clone()).ok();
    let mut store = Store::open(path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut example = Example {
        session: &record.session,
        scenario,
        result: Value::Null,
    };
    let request = Request {
        session: "alice",
        key: &key,
        instance: "poll",
        owning_row: input["event"]["row"].as_str().unwrap(),
        action_node: "Approve",
        now: server["now"].as_u64().unwrap(),
        gesture: gesture.as_ref(),
        presence: None,
    };
    let result = match commit_review(&mut store, &mut labels, &record, request, &mut example) {
        Ok(()) => example.result,
        Err(reason) => json!(reason),
    };
    println!("{result}");
}
