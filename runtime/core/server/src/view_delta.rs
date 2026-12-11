//! Diffs authorized subscription output from the last state sent to a client.
//! Shared view computation and subscription scheduling belong to the caller.

use std::collections::BTreeSet;

use commonfabric_core_oplib::value::same_json;
use serde_json::{Value, json};

/// Selects the view and optional prediction from an authorized read response.
pub(crate) fn visible_state(reply: &Value) -> Value {
    let mut state = json!({"view": reply["view"]});
    if let Some(prediction) = reply.get("prediction") {
        state["prediction"] = prediction.clone();
    }
    state
}

/// Encodes replacements, object-key removals, and array splices between visible states.
pub(crate) fn changes(old: &Value, new: &Value) -> Vec<Value> {
    let mut output = Vec::new();
    diff(old, new, &mut Vec::new(), &mut output);
    output
}

fn diff(old: &Value, new: &Value, path: &mut Vec<Value>, output: &mut Vec<Value>) {
    if same_json(old, new) {
        return;
    }
    match (old, new) {
        (Value::Object(before), Value::Object(after)) => {
            let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
            for key in keys {
                path.push(json!(key));
                if let Some(value) = after.get(key) {
                    if let Some(previous) = before.get(key) {
                        diff(previous, value, path, output);
                    } else {
                        output.push(json!({"path": path, "value": value}));
                    }
                } else {
                    output.push(json!({"path": path, "remove": true}));
                }
                path.pop();
            }
        }
        (Value::Array(before), Value::Array(after)) if before.len() == after.len() => {
            for (index, (previous, value)) in before.iter().zip(after).enumerate() {
                path.push(json!(index));
                diff(previous, value, path, output);
                path.pop();
            }
        }
        (Value::Array(before), Value::Array(after)) => {
            let prefix = before
                .iter()
                .zip(after)
                .take_while(|(a, b)| same_json(a, b))
                .count();
            let suffix = before[prefix..]
                .iter()
                .rev()
                .zip(after[prefix..].iter().rev())
                .take_while(|(a, b)| same_json(a, b))
                .count();
            output.push(json!({
                "path": path,
                "splice": {
                    "index": prefix,
                    "deleteCount": before.len() - prefix - suffix,
                    "items": &after[prefix..after.len() - suffix],
                },
            }));
        }
        _ => output.push(json!({"path": path, "value": new})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn child<'a>(parent: &'a mut Value, part: &Value) -> &'a mut Value {
        match part.as_str() {
            Some(key) => parent.as_object_mut().unwrap().get_mut(key).unwrap(),
            None => {
                let position = index(part);
                parent.as_array_mut().unwrap().get_mut(position).unwrap()
            }
        }
    }

    fn index(number: &Value) -> usize {
        usize::try_from(number.as_u64().unwrap()).unwrap()
    }

    fn apply(state: &mut Value, changes: &[Value]) {
        for change in changes {
            let path = change["path"].as_array().unwrap();
            let (leaf, ancestors) = path.split_last().unwrap();
            let parent = ancestors.iter().fold(&mut *state, child);
            if let Some(splice) = change.get("splice") {
                let start = index(&splice["index"]);
                let end = start + index(&splice["deleteCount"]);
                let items = splice["items"].as_array().unwrap().iter().cloned();
                child(parent, leaf)
                    .as_array_mut()
                    .unwrap()
                    .splice(start..end, items);
            } else if let Some(key) = leaf.as_str() {
                let object = parent.as_object_mut().unwrap();
                if change.get("remove") == Some(&Value::Bool(true)) {
                    assert!(object.remove(key).is_some());
                } else {
                    object.insert(key.to_owned(), change.get("value").unwrap().clone());
                }
            } else {
                *child(parent, leaf) = change.get("value").unwrap().clone();
            }
        }
    }

    #[test]
    fn visible_state_excludes_actor_and_response_metadata() {
        let reply = json!({
            "actor": {"id": "ada"},
            "revision": 8,
            "ok": true,
            "view": null,
            "prediction": {"snapshot": {"marks": {}}},
            "patches": ["internal"]
        });
        assert_eq!(
            visible_state(&reply),
            json!({"view":null,"prediction":{"snapshot":{"marks":{}}}})
        );
        assert_eq!(
            visible_state(&json!({"view":{}, "actor":{"id":"bea"}})),
            json!({"view":{}})
        );
    }

    #[test]
    fn delta_restores_fresh_view_and_prediction_with_literal_json_keys() {
        let mut current = json!({
            "view": {
                "0": "object member",
                "__proto__": {"constructor": {"old": 0}},
                "rows": [{"count": 1}, {"count": 5}]
            },
            "prediction": {"snapshot": {"marks": {"old": {"vote": "green"}}}}
        });
        let fresh = json!({
            "view": {
                "0": null,
                "__proto__": {"constructor": {"prototype": 1}},
                "rows": [{"count": 2}, {"count": 5}]
            },
            "prediction": {"snapshot": {"marks": {"new": {"vote": "yellow"}}}}
        });
        let changes = changes(&current, &fresh);
        assert_eq!(
            changes,
            vec![
                json!({"path":["prediction","snapshot","marks","new"],"value":{"vote":"yellow"}}),
                json!({"path":["prediction","snapshot","marks","old"],"remove":true}),
                json!({"path":["view","0"],"value":null}),
                json!({"path":["view","__proto__","constructor","old"],"remove":true}),
                json!({"path":["view","__proto__","constructor","prototype"],"value":1}),
                json!({"path":["view","rows",0,"count"],"value":2}),
            ]
        );
        apply(&mut current, &changes);
        assert_eq!(current, fresh);
    }

    #[test]
    fn applies_shape_changes_and_optional_prediction_across_turns() {
        let initial = json!({"view":{"rows":[1, 2],"label":"open"}});
        let outcomes = [
            initial.clone(),
            json!({"view":{"rows":[1, 2, 3],"label":"open"},"prediction":{"snapshot":{}}}),
            json!({"view":{"rows":[1, 2, 3],"label":{"set":"closed"}}}),
            json!({"view":{"rows":[]}}),
        ];
        let mut current = initial;
        for (index, fresh) in outcomes.into_iter().enumerate() {
            let delta = changes(&current, &fresh);
            if index == 0 {
                assert!(delta.is_empty());
            }
            if index == 1 {
                assert_eq!(
                    delta,
                    vec![
                        json!({"path":["prediction"],"value":{"snapshot":{}}}),
                        json!({"path":["view","rows"],"splice":{"index":2,"deleteCount":0,"items":[3]}}),
                    ]
                );
            }
            apply(&mut current, &delta);
            assert_eq!(current, fresh);
        }
    }

    #[test]
    fn appends_one_message_and_removes_only_the_changed_array_range() {
        let a = json!({"text":"first","id":1});
        let b = json!({"text":"second","id":2});
        let c = json!({"text":"third","id":3});
        let mut state = json!({"view":{"messages":[a,b]}});
        let appended = json!({"view":{"messages":[a,b,c]}});
        let delta = changes(&state, &appended);
        assert_eq!(
            delta,
            vec![
                json!({"path":["view","messages"],"splice":{"index":2,"deleteCount":0,"items":[c]}})
            ]
        );
        apply(&mut state, &delta);
        assert_eq!(state, appended);
        let removed = json!({"view":{"messages":[a,c]}});
        let delta = changes(&state, &removed);
        assert_eq!(
            delta,
            vec![
                json!({"path":["view","messages"],"splice":{"index":1,"deleteCount":1,"items":[]}})
            ]
        );
        apply(&mut state, &delta);
        assert_eq!(state, removed);
    }
}

#[cfg(test)]
#[test]
fn visible_delta_tracks_signed_zero_under_arrays_and_splice_boundaries() {
    let previous = json!({"view":{"sample":[-0.0]}});
    let next = json!({"view":{"sample":[0.0]}});
    let diff = changes(&previous, &next);
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0]["path"], json!(["view", "sample", 0]));
    assert_eq!(diff[0]["value"].as_f64().unwrap().to_bits(), 0);
    let longer = json!({"view":{"sample":[0.0,1]}});
    let splice = changes(&previous, &longer);
    assert_eq!(splice[0]["splice"]["index"], 0);
    assert_eq!(splice[0]["splice"]["deleteCount"], 1);
    assert_eq!(
        splice[0]["splice"]["items"][0].as_f64().unwrap().to_bits(),
        0
    );
}
