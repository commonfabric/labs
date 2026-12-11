//! Reuses actor-independent view fields within one immutable snapshot and role.

use std::{collections::BTreeMap, sync::Arc};

use serde::{
    Deserialize,
    de::value::{Error, StrDeserializer},
};
use serde_json::{Value, json};

use super::{
    Actor, CompiledPlan, Context, Expr, Result, Role, Row, Snapshot, eval, failure, message,
    refused, validate_snapshot,
};

type CachedFields = BTreeMap<usize, Result<Value>>;

/// A read-only snapshot bound to a verified plan, role, and shared view values.
pub struct PreparedView {
    plan: Arc<CompiledPlan>,
    snapshot: Snapshot,
    role: Role,
    shared: CachedFields,
    time: Option<i64>,
}

/// Compact immutable state of a prepared view between consumers.
pub struct ParkedView {
    plan: Arc<CompiledPlan>,
    bytes: Box<[u8]>,
    role: Role,
    time: Option<i64>,
}

impl ParkedView {
    pub fn byte_len(&self) -> usize {
        self.bytes.len() + size_of::<Self>()
    }

    /// The buffer is private and can only be constructed from a verified prepared view.
    pub fn wake(&self) -> Option<PreparedView> {
        let (snapshot, fields): (Snapshot, BTreeMap<usize, Value>) =
            serde_json::from_slice(&self.bytes).ok()?;
        Some(PreparedView {
            plan: Arc::clone(&self.plan),
            snapshot,
            shared: fields
                .into_iter()
                .map(|(index, value)| (index, Ok(value)))
                .collect(),
            role: self.role,
            time: self.time,
        })
    }
}

struct LimitedBuffer {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for LimitedBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl CompiledPlan {
    /// Validates an immutable snapshot and prepares the actor-independent view fields
    /// shared by already-authorized viewers of one role.
    pub fn prepare_view(
        self: &Arc<Self>,
        snapshot: Value,
        role: &str,
    ) -> std::result::Result<PreparedView, String> {
        self.prepare_timed_view(snapshot, role, None)
    }

    pub fn prepare_timed_view(
        self: &Arc<Self>,
        snapshot: Value,
        role: &str,
        time: Option<i64>,
    ) -> std::result::Result<PreparedView, String> {
        let role = parse_role(role).ok_or_else(|| "Unknown viewer role".to_owned())?;
        let snapshot = serde_json::from_value(snapshot).map_err(|error| error.to_string())?;
        validate_snapshot(&self.tables, &snapshot, "invalid_snapshot")
            .map_err(|error| error.message)?;
        let mut shared = CachedFields::new();
        if self.all_rows_visible()
            && let Expr::Object(fields) = &self.view
        {
            let actor = Actor {
                id: String::new(),
                role,
            };
            let args = Row::new();
            let context = view_context(self, &actor, &snapshot, &args, time);
            for &index in &self.shared_fields {
                let (name, value) = &fields[index];
                shared.insert(index, evaluate_field(&context, name, value));
            }
        }
        Ok(PreparedView {
            plan: Arc::clone(self),
            snapshot,
            role,
            shared,
            time,
        })
    }
}

impl PreparedView {
    /// Packs successful shared fields and their source snapshot within the parked-cache budget.
    pub fn park(&self, limit: usize) -> Option<ParkedView> {
        let mut buffer = LimitedBuffer {
            bytes: Vec::new(),
            limit: limit.checked_sub(size_of::<ParkedView>())?,
        };
        let fields: BTreeMap<_, _> = self
            .shared
            .iter()
            .map(|(index, result)| Some((*index, result.as_ref().ok()?)))
            .collect::<Option<_>>()?;
        serde_json::to_writer(&mut buffer, &(&self.snapshot, fields)).ok()?;
        Some(ParkedView {
            plan: Arc::clone(&self.plan),
            bytes: buffer.bytes.into_boxed_slice(),
            role: self.role,
            time: self.time,
        })
    }

    /// Evaluates a view for an already-authorized actor of the prepared role.
    /// The optional reply snapshot includes only rows visible to this actor.
    pub fn read(&self, actor_id: &str, role: &str, include_snapshot: bool) -> Value {
        message(self.read_view(actor_id, role, include_snapshot))
    }

    fn read_view(&self, actor_id: &str, role: &str, include_snapshot: bool) -> Result<Value> {
        if actor_id.is_empty() {
            return Err(failure("invalid_request", "Missing actor identity"));
        }
        if parse_role(role) != Some(self.role) {
            return Err(refused("Viewer role does not match prepared view"));
        }
        let actor = Actor {
            id: actor_id.to_owned(),
            role: self.role,
        };
        let args = Row::new();
        let context = view_context(&self.plan, &actor, &self.snapshot, &args, self.time);
        let view = evaluate_view(&context, &self.plan.view, Some(&self.shared))?;
        let mut reply = json!({"ok":true,"view":view,"patches":[]});
        if include_snapshot {
            let visible: BTreeMap<_, BTreeMap<_, _>> = self
                .plan
                .tables
                .iter()
                .map(|(name, schema)| {
                    let rows = self
                        .snapshot
                        .get(name)
                        .into_iter()
                        .flatten()
                        .filter(|(key, row)| schema.allows_read(&actor, key, row))
                        .collect();
                    (name, rows)
                })
                .collect();
            reply["snapshot"] = json!(visible);
        }
        Ok(reply)
    }
}

fn view_context<'a>(
    plan: &'a CompiledPlan,
    actor: &'a Actor,
    snapshot: &'a Snapshot,
    args: &'a Row,
    time: Option<i64>,
) -> Context<'a> {
    Context {
        plan,
        actor,
        snapshot,
        args,
        id: None,
        time,
        item: None,
        callback: None,
        base: None,
        fold_fuel: None,
        locals: &[],
    }
}

pub(super) fn parse_role(role: &str) -> Option<Role> {
    Role::deserialize(StrDeserializer::<Error>::new(role)).ok()
}

pub(super) fn evaluate_view(
    context: &Context,
    view: &Expr,
    shared: Option<&CachedFields>,
) -> Result<Value> {
    let Expr::Object(fields) = view else {
        return eval(context, view);
    };
    let view = fields
        .iter()
        .enumerate()
        .map(|(index, (name, value))| {
            let evaluated = shared
                .and_then(|shared| shared.get(&index))
                .cloned()
                .unwrap_or_else(|| evaluate_field(context, name, value))?;
            Ok((name.clone(), evaluated))
        })
        .collect::<Result<_>>()?;
    Ok(Value::Object(view))
}

fn evaluate_field(context: &Context, _name: &str, value: &Expr) -> Result<Value> {
    #[cfg(test)]
    EVALUATIONS.with_borrow_mut(|counts| {
        *counts.entry(_name.to_owned()).or_default() += 1;
    });
    eval(context, value)
}

#[cfg(test)]
thread_local! {
    static EVALUATIONS: std::cell::RefCell<BTreeMap<String, usize>> = const {
        std::cell::RefCell::new(BTreeMap::new())
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked_ballot_fixture() -> (Value, Value) {
        EVALUATIONS.with_borrow_mut(BTreeMap::clear);
        let plan = json!({
            "tables":{
                "options":{"fields":{"title":"string"},"write":"owner"},
                "roster":{"fields":{"name":"string"},"write":"self"},
                "votes":{"fields":{"issuer":"string","optionId":"string","color":"string"},"write":"issuer"}
            },
            "events":{},
            "initial":{"options":{"salad":{"title":"Salad"},"sushi":{"title":"Sushi"}}},
            "view":{
                "joined":{"$":"exists","table":"roster","key":{"$":"actor"}},
                "ownVotes":{"$":"rows","table":"votes","where":{"issuer":{"$":"actor"}},"project":["optionId","color"]},
                "tallies":{"$":"groupCount","rows":{"$":"rows","table":"votes","where":{"color":"green"}},"field":"optionId"},
                "ranking":{"$":"sort","sort":[{"field":"green","desc":true}],"rows":{
                    "$":"map","rows":{"$":"rows","table":"options"},"value":{
                        "title":{"$":"item","field":"title"},
                        "green":{"$":"count","rows":{"$":"rows","table":"votes","where":{
                            "color":"green","optionId":{"$":"item","field":"$key"}
                        }}}
                    }
                }}
            }
        });
        let mut snapshot = plan["initial"].clone();
        snapshot["roster"] = json!({"ada":{"name":"Ada"},"bea":{"name":"Bea"}});
        snapshot["votes"] = json!({
            "[\"ada\",\"salad\"]":{"issuer":"ada","optionId":"salad","color":"green"},
            "[\"bea\",\"sushi\"]":{"issuer":"bea","optionId":"sushi","color":"red"}
        });
        (plan, snapshot)
    }

    fn fresh(plan: &CompiledPlan, snapshot: &Value, id: &str, role: &str) -> Value {
        plan.evaluate(json!({
            "op":"read","actor":{"id":id,"role":role},"snapshot":snapshot
        }))
    }

    fn evaluation_count(field: &str) -> usize {
        EVALUATIONS.with_borrow(|counts| counts.get(field).copied().unwrap_or_default())
    }

    #[test]
    fn shares_ranking_and_tallies_across_three_distinct_readers() {
        let (source, snapshot) = ranked_ballot_fixture();
        let plan = Arc::new(CompiledPlan::compile(source).unwrap());
        let prepared = plan.prepare_view(snapshot.clone(), "writer").unwrap();
        assert_eq!(evaluation_count("ranking"), 1);
        assert_eq!(evaluation_count("tallies"), 1);
        assert_eq!(evaluation_count("ownVotes"), 0);
        let ids = ["ada", "bea", "cy"];
        let replies = ids.map(|actor| prepared.read(actor, "writer", true));
        assert_eq!(evaluation_count("ranking"), 1);
        assert_eq!(evaluation_count("tallies"), 1);
        assert_eq!(evaluation_count("ownVotes"), 3);
        assert_eq!(
            replies[0]["view"]["ownVotes"],
            json!([{"optionId":"salad","color":"green"}])
        );
        assert_eq!(
            replies[1]["view"]["ownVotes"],
            json!([{"optionId":"sushi","color":"red"}])
        );
        assert_eq!(replies[2]["view"]["ownVotes"], json!([]));
        for (id, reply) in ids.into_iter().zip(replies) {
            assert_eq!(reply, fresh(&plan, &snapshot, id, "writer"));
        }
        assert_eq!(evaluation_count("ranking"), 4);
        assert_eq!(evaluation_count("tallies"), 4);
        assert_eq!(evaluation_count("ownVotes"), 6);
    }

    #[test]
    fn binds_cached_values_to_one_snapshot_and_one_role() {
        let (source, snapshot) = ranked_ballot_fixture();
        let plan = Arc::new(CompiledPlan::compile(source).unwrap());
        let old = plan.prepare_view(snapshot.clone(), "writer").unwrap();
        let mut updated = snapshot.clone();
        updated["votes"]["[\"bea\",\"sushi\"]"]["color"] = json!("green");
        let new = plan.prepare_view(updated.clone(), "writer").unwrap();
        assert_eq!(evaluation_count("ranking"), 2);
        assert_eq!(evaluation_count("tallies"), 2);
        for role in ["owner", "reader", "unknown"] {
            assert_eq!(old.read("ada", role, true)["error"]["code"], "refused");
        }
        assert_eq!(
            old.read("", "writer", true)["error"]["code"],
            "invalid_request"
        );
        assert_eq!(evaluation_count("ownVotes"), 0);
        let old_view = old.read("bea", "writer", true);
        let new_view = new.read("bea", "writer", true);
        assert_ne!(old_view["view"]["ranking"], new_view["view"]["ranking"]);
        assert_ne!(old_view["view"]["tallies"], new_view["view"]["tallies"]);
        assert_eq!(evaluation_count("ranking"), 2);
        assert_eq!(old_view, fresh(&plan, &snapshot, "bea", "writer"));
        assert_eq!(new_view, fresh(&plan, &updated, "bea", "writer"));
    }

    #[test]
    fn restricted_plan_evaluates_each_view_under_the_actual_actor() {
        let (mut source, snapshot) = ranked_ballot_fixture();
        source["tables"]["votes"]["read"] = json!("issuer");
        let plan = Arc::new(CompiledPlan::compile(source).unwrap());
        assert!(!plan.all_rows_visible());
        let prepared = plan.prepare_view(snapshot.clone(), "reader").unwrap();
        assert_eq!(evaluation_count("ranking"), 0);
        let ada = prepared.read("ada", "reader", true);
        let bea = prepared.read("bea", "reader", true);
        assert_eq!(evaluation_count("ranking"), 2);
        assert_eq!(evaluation_count("tallies"), 2);
        assert_eq!(ada["snapshot"]["votes"].as_object().unwrap().len(), 1);
        assert_eq!(bea["snapshot"]["votes"].as_object().unwrap().len(), 1);
        assert_ne!(ada["view"]["tallies"], bea["view"]["tallies"]);
        assert_eq!(ada, fresh(&plan, &snapshot, "ada", "reader"));
        assert_eq!(bea, fresh(&plan, &snapshot, "bea", "reader"));
    }

    #[test]
    fn request_dependencies_in_inactive_branches_are_excluded_from_the_cache() {
        let (mut source, snapshot) = ranked_ballot_fixture();
        source["view"]["conditional"] = json!({
            "$":"if","test":true,"then":"visible","else":[{"$":"eventId"},{"$":"arg","name":"unused"}]
        });
        let plan = Arc::new(CompiledPlan::compile(source).unwrap());
        let prepared = plan.prepare_view(snapshot.clone(), "writer").unwrap();
        assert_eq!(evaluation_count("conditional"), 0);
        let first = prepared.read("ada", "writer", false);
        let second = prepared.read("bea", "writer", false);
        assert_eq!(evaluation_count("conditional"), 2);
        for (id, reply) in [("ada", first), ("bea", second)] {
            assert!(reply.get("snapshot").is_none());
            assert_eq!(reply["view"], fresh(&plan, &snapshot, id, "writer")["view"]);
            assert_eq!(reply["view"]["conditional"], "visible");
        }
    }
}
