//! Verified input sets for the local row evaluator.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    CompiledPlan, Read, Tables,
    expression::{Expr, TextOperation},
};

#[derive(Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ViewInputs {
    pub relations: BTreeMap<String, ReadClass>,
    pub time_bucket: bool,
    pub request: bool,
    pub viewer: bool,
}

/// These classes come from the verified relation schema, never the declared set.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReadClass {
    Public,
    Issuer,
    ActorKey,
}

pub(super) fn present<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<ViewInputs>, D::Error> {
    ViewInputs::deserialize(input).map(Some)
}

impl ViewInputs {
    pub(super) fn of(tables: &Tables, expr: &Expr) -> Self {
        let mut inputs = Self::default();
        inputs.visit(tables, expr);
        inputs
    }

    fn relation(&mut self, tables: &Tables, name: &str) {
        let class = match tables[name].read {
            Read::All => ReadClass::Public,
            Read::Issuer => ReadClass::Issuer,
            Read::SelfOnly => ReadClass::ActorKey,
        };
        self.viewer |= class != ReadClass::Public;
        self.relations.insert(name.into(), class);
    }

    fn visit_array(&mut self, tables: &Tables, source: &super::expression::ArrayInput) {
        self.request = true;
        if let super::expression::ArrayInput::Computed(expr) = source {
            self.visit(tables, expr);
        }
    }

    fn visit(&mut self, tables: &Tables, expr: &Expr) {
        match expr {
            Expr::Actor => self.viewer = true,
            Expr::Arg(_) | Expr::Input { .. } | Expr::Local(_) | Expr::EventId | Expr::Time => {
                self.request = true
            }
            Expr::UtcDay => self.time_bucket = true,
            Expr::Literal(_) | Expr::Item(_) => {}
            Expr::Array(items) | Expr::Key(items) | Expr::TextJoin(items) => {
                for value in items {
                    self.visit(tables, value);
                }
            }
            Expr::Object(fields) => {
                for (_, value) in fields {
                    self.visit(tables, value);
                }
            }
            Expr::Get { table, key, .. } => {
                self.relation(tables, table);
                self.visit(tables, key);
            }
            Expr::FindKey { table, value, .. } => {
                self.relation(tables, table);
                self.visit(tables, value);
            }
            Expr::Rows { table, query } => {
                self.relation(tables, table);
                if let Some((relation, _)) = &query.require_key {
                    self.relation(tables, relation);
                }
                for (_, value) in &query.filters {
                    self.visit(tables, value);
                }
            }
            Expr::Grouped(grouped) => {
                self.relation(tables, &grouped.left.table);
                self.relation(tables, &grouped.right.table);
            }
            Expr::Join(join) => {
                self.relation(tables, &join.left.table);
                self.relation(tables, &join.right.table);
            }
            Expr::Quantify { table, value, .. } => {
                self.relation(tables, table);
                self.visit(tables, value);
            }
            Expr::Nearest(nearest) => self.relation(tables, &nearest.relation),
            #[cfg(feature = "flat-map")]
            Expr::FlatMap(flat) => self.relation(tables, &flat.table),
            Expr::Numeric(number) => {
                for operand in &number.args {
                    self.visit(tables, operand);
                }
            }
            Expr::ArrayRead { index, source } => {
                self.visit_array(tables, source);
                self.request = true;
                if let Some((index, fallback)) = index {
                    self.visit(tables, index);
                    self.visit(tables, fallback);
                }
            }
            Expr::ArrayCallback {
                predicate, source, ..
            } => {
                self.visit_array(tables, source);
                self.request = true;
                self.visit(tables, predicate);
            }
            Expr::ArrayIncludes {
                needle, position, ..
            } => {
                self.request = true;
                self.visit(tables, needle);
                if let Some(position) = position {
                    self.visit(tables, position);
                }
            }
            Expr::Count(value) | Expr::Not(value) => self.visit(tables, value),
            Expr::ArrayJoin(source, separator) => {
                self.visit_array(tables, source);
                if let Some(separator) = separator {
                    self.visit(tables, separator);
                }
            }
            Expr::Text(value, operation) => {
                self.visit(tables, value);
                let (argument, end) = match operation {
                    TextOperation::Match {
                        needle, position, ..
                    } => (needle, position),
                    TextOperation::Range { start, end, .. } => (start, end),
                    TextOperation::Access {
                        position, fallback, ..
                    } => (position, fallback),
                    TextOperation::Split(separator, limit) => {
                        self.request = true;
                        for expr in separator.iter().chain(limit) {
                            self.visit(tables, expr);
                        }
                        return;
                    }
                    TextOperation::Length | TextOperation::Trim(_) => return,
                };
                self.visit(tables, argument);
                if let Some(end) = end {
                    self.visit(tables, end);
                }
            }
            Expr::Aggregate { source, .. } | Expr::Sort { source, .. } => {
                self.visit(tables, source)
            }
            Expr::Map { source, value } => {
                self.visit(tables, source);
                self.visit(tables, value);
            }
            Expr::If { test, yes, no } => {
                self.visit(tables, test);
                self.visit(tables, yes);
                self.visit(tables, no);
            }
            Expr::Eq(left, right) | Expr::Less(left, right) | Expr::Arithmetic(_, left, right) => {
                self.visit(tables, left);
                self.visit(tables, right);
            }
        }
    }
}

impl CompiledPlan {
    pub fn view_inputs(&self) -> &ViewInputs {
        &self.view_inputs
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn checks_both_branches_nested_keys_filters_references_and_time() {
        let mut plan = json!({
            "tables":{
                "posts":{"write":"writer","fields":{"title":"string","parent":"string"}},
                "parents":{"write":"writer","fields":{"title":"string"}},
                "prefs":{"write":"self","read":"self","fields":{"key":"string"}},
                "keys":{"write":"writer","fields":{"key":"string"}},
                "spare":{"write":"writer","fields":{"tag":"string"}},
                "ranges":{"write":"self","read":"self","fields":{"start":"integer"}}
            },
            "initial":{},"events":{},
            "view":{
                "result":{"$":"if", "test":false,
                    "then":{"$":"rows","table":"posts",
                        "where":{"title":{"$":"get","table":"prefs","key":{"$":"actor"},"field":"key"}},
                        "requireKey":{"table":"parents","field":"parent"}},
                    "else":{"$":"get","table":"parents",
                        "key":{"$":"get","table":"keys","key":"the-key","field":"key"},
                        "field":"title"}},
                "day":{"$":"utcDay"},
                "excerpt":{"$":"stringSlice","value":"sample","start":{"$":"get","table":"ranges","key":{"$":"actor"},"field":"start"}}
            }
        });
        let declared = json!({
            "relations":{"posts":"public","parents":"public","prefs":"actorKey","keys":"public","ranges":"actorKey"},
            "timeBucket":true,"request":false,"viewer":true
        });
        let legacy = CompiledPlan::compile(plan.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(legacy.view_inputs()).unwrap(),
            declared
        );
        plan["viewInputs"] = declared;
        assert!(CompiledPlan::compile(plan.clone()).is_ok());
        for relation in ["posts", "parents", "prefs", "keys", "ranges"] {
            let mut incomplete = plan.clone();
            incomplete["viewInputs"]["relations"]
                .as_object_mut()
                .unwrap()
                .remove(relation);
            assert!(CompiledPlan::compile(incomplete).is_err(), "{relation}");
        }
        for (field, value) in [
            ("timeBucket", json!(false)),
            ("viewer", json!(false)),
            ("request", json!(true)),
        ] {
            let mut wrong = plan.clone();
            wrong["viewInputs"][field] = value;
            assert!(CompiledPlan::compile(wrong).is_err(), "{field}");
        }
        plan["viewInputs"] = Value::Null;
        assert!(CompiledPlan::compile(plan).is_err());
    }

    #[test]
    fn exported_projection_uses_the_same_verified_relation_set() {
        let mut plan = json!({
            "tables":{"rooms":{"write":"writer","fields":{"number":"integer","name":"string"}}},
            "initial":{},"events":{},
            "view":{"rooms":{"$":"rows","table":"rooms","limit":2,"project":["number"]}},
            "viewInputs":{"relations":{"rooms":"public"},"timeBucket":false,"request":false,"viewer":false}
        });
        let compiled = CompiledPlan::compile(plan.clone()).unwrap();
        assert_eq!(
            compiled.public_export_schema("rooms"),
            Some(BTreeMap::from([("number".into(), "integer")]))
        );
        plan["viewInputs"]["relations"] = json!({});
        assert!(CompiledPlan::compile(plan).is_err());
    }

    #[test]
    fn nearest_cannot_declare_a_protected_relation_public() {
        let mut plan = json!({
            "tables":{"points":{"write":"issuer","read":"issuer","fields":{"x":"integer","issuer":"string"}}},
            "initial":{},"events":{},
            "view":{"hits":{"$":"nearest","table":"points","columns":["x"],"target":[0],"metric":"euclidean","limit":5}},
            "viewInputs":{"relations":{"points":"issuer"},"timeBucket":false,"request":false,"viewer":true}
        });
        assert!(CompiledPlan::compile(plan.clone()).is_ok());
        plan["viewInputs"]["relations"]["points"] = json!("public");
        assert!(CompiledPlan::compile(plan).is_err());
    }
}
