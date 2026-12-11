//! Exhaustive nearest over a direct relation with components rounded to binary32.

use commonfabric_core_oplib::{
    Fault, Fuel,
    vector::{Metric, Prepared, Vector},
};
use serde_json::{Value, json};

use crate::{CompiledPlan, Context, FieldType, Read, Result, Row, Tables, invalid, table};

pub struct Nearest {
    pub relation: String,
    pub issuer_only: bool,
    pub columns: Vec<String>,
    pub target: Vector,
    pub metric: Metric,
    pub limit: usize,
}

impl Nearest {
    pub(crate) fn compile(tables: &Tables, source: &Row) -> Result<Self> {
        let bad = || invalid("Invalid direct nearest search");
        if source.len() != 6 {
            return Err(bad());
        }
        let relation = source
            .get("table")
            .ok_or_else(bad)?
            .as_str()
            .ok_or_else(bad)?;
        let schema = table(tables, relation)?;
        let issuer_only = match schema.read {
            Read::All => false,
            Read::Issuer => true,
            Read::SelfOnly => return Err(bad()),
        };
        let fields = source
            .get("columns")
            .ok_or_else(bad)?
            .as_array()
            .filter(|columns| (1..=32).contains(&columns.len()))
            .ok_or_else(bad)?;
        let mut columns = Vec::with_capacity(fields.len());
        for value in fields {
            let field = value
                .as_str()
                .filter(|field| matches!(schema.fields.get(*field), Some(FieldType::Integer)))
                .ok_or_else(bad)?;
            columns.push(field.to_owned());
        }
        let coordinates = source
            .get("target")
            .ok_or_else(bad)?
            .as_array()
            .filter(|values| values.len() == columns.len())
            .ok_or_else(bad)?;
        let mut target = Vec::with_capacity(coordinates.len());
        for value in coordinates {
            target.push(value.as_f64().ok_or_else(bad)?);
        }
        let metric = match source.get("metric").ok_or_else(bad)?.as_str() {
            Some("cosine") => Metric::Cosine,
            Some("euclidean") => Metric::Euclidean,
            _ => return Err(bad()),
        };
        let limit = source
            .get("limit")
            .ok_or_else(bad)?
            .as_u64()
            .filter(|limit| (1..=200).contains(limit))
            .ok_or_else(bad)? as usize;
        Ok(Self {
            relation: relation.into(),
            issuer_only,
            columns,
            target: Vector::new("numbers", &target, &mut Fuel::new(32)).map_err(|_| bad())?,
            metric,
            limit,
        })
    }

    pub fn vector(&self, row: &Row, fuel: &mut Fuel) -> std::result::Result<Vector, Fault> {
        let components = self
            .columns
            .iter()
            .map(|column| row.get(column).and_then(Value::as_f64))
            .collect::<Option<Vec<_>>>()
            .ok_or(Fault::Range)?;
        Vector::new("numbers", &components, fuel)
    }

    pub fn hit(key: &str, row: &Row, distance: f64) -> Value {
        let mut row = row.clone();
        row.insert("$key".into(), json!(key));
        json!({"row":row,"distance":distance})
    }

    pub(crate) fn read(&self, context: &Context<'_>) -> Result<Value> {
        let schema = table(&context.plan.tables, &self.relation)?;
        let mut fuel = Fuel::new(16_000_000);
        let bad = |fault| match fault {
            Fault::Fuel => invalid("Nearest search exceeded its work bound"),
            _ => invalid("Invalid nearest source vector"),
        };
        let query = Prepared::new(&self.target, self.metric, &mut fuel).map_err(bad)?;
        let relation = context.relation(&self.relation)?;
        type Hit<'a> = (f64, &'a String, &'a Row);
        fn order((a, a_key, _): &Hit<'_>, (b, b_key, _): &Hit<'_>) -> std::cmp::Ordering {
            a.total_cmp(b).then(a_key.cmp(b_key))
        }
        let mut matches = Vec::with_capacity(2 * self.limit);
        for (key, row) in relation.as_deref().into_iter().flatten() {
            if !schema.allows_read(context.actor, key, row) {
                continue;
            }
            let vector = self.vector(row, &mut fuel).map_err(bad)?;
            if let Some(distance) = query
                .distance(
                    vector.source(),
                    vector.components().iter().copied(),
                    &mut fuel,
                )
                .map_err(bad)?
            {
                matches.push((distance, key, row));
                if matches.len() == 2 * self.limit {
                    // Discard the farther half before scanning more candidates.
                    matches.select_nth_unstable_by(self.limit, order);
                    matches.truncate(self.limit);
                }
            }
        }
        matches.sort_unstable_by(order);
        Ok(json!(
            matches
                .into_iter()
                .take(self.limit)
                .map(|(distance, key, row)| Self::hit(key, row, distance))
                .collect::<Vec<_>>()
        ))
    }
}

impl CompiledPlan {
    /// The indexed host path is available only for a single direct nearest output.
    pub fn direct_nearest(&self) -> Option<(&str, &Nearest)> {
        use crate::expression::Expr;
        let Expr::Object(fields) = &self.view else {
            return None;
        };
        let [(name, Expr::Nearest(nearest))] = fields.as_slice() else {
            return None;
        };
        Some((name, nearest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Value {
        json!({
            "tables":{"points":{"write":"issuer","read":"issuer","fields":{"issuer":"string","n":"integer"}}},
            "initial":{},"events":{},
            "view":{"hits":{"$":"nearest","table":"points","columns":["n"],"target":[0],"metric":"euclidean","limit":1}}
        })
    }

    #[test]
    fn refuses_unbounded_non_numeric_and_non_view_queries() {
        for (field, value) in [
            ("limit", json!(201)),
            ("columns", json!(["issuer"])),
            ("target", json!([0, 1])),
        ] {
            let mut source = plan();
            source["view"]["hits"][field] = value;
            assert!(CompiledPlan::compile(source).is_err());
        }
        let mut malformed = plan();
        let hit = malformed["view"]["hits"].as_object_mut().unwrap();
        hit.insert("unknown".into(), json!(1));
        assert!(CompiledPlan::compile(malformed).is_err());
        let mut nested = plan();
        nested["view"]["second"] = json!("additional");
        assert!(CompiledPlan::compile(nested).is_err());
    }

    #[test]
    fn closest_hidden_candidate_cannot_change_an_issuer_window() {
        let plan = CompiledPlan::compile(plan()).unwrap();
        let mut request = json!({
            "op":"read", "actor":{"id":"alice","role":"reader"},
            "snapshot":{"points":{
                "[\"alice\",\"x\"]":{"issuer":"alice","n":5},
                "[\"alice\",\"a\"]":{"issuer":"alice","n":5}
            }}
        });
        let expected = plan.evaluate(request.clone());
        assert_eq!(
            expected["view"]["hits"],
            json!([
                {"row":{"$key":"[\"alice\",\"a\"]","issuer":"alice","n":5},"distance":5.0}
            ])
        );
        request["snapshot"]["points"]["[\"bob\",\"hidden\"]"] = json!({"issuer":"bob","n":0});
        assert_eq!(plan.evaluate(request), expected);
    }
}
