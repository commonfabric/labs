//! Keeps tab-local scalar plans out of every durable event path.

use serde_json::{Value, json};

use crate::{Failure, Result};

fn invalid() -> Failure {
    Failure::new(409, "Install a plain tab-local scalar plan")
}

const INPUT_ROWS: usize = 100;
const INPUT_BYTES: usize = 65_536;

pub(in crate::store) fn require_plain_scope(db: &rusqlite::Connection, scope: &str) -> Result<()> {
    if !scope.is_empty() || crate::store::has_cfc_metadata(db)? {
        return Err(Failure::new(
            403,
            "Tab-local inputs require a plain public scope",
        ));
    }
    Ok(())
}

pub(in crate::store) fn check_extent(inputs: &[String], view: &Value) -> Result<()> {
    if !inputs.is_empty()
        && (inputs.iter().any(|name| {
            view[name]
                .as_array()
                .is_none_or(|rows| rows.len() > INPUT_ROWS)
        }) || view.to_string().len() > INPUT_BYTES)
    {
        return Err(Failure::new(
            409,
            "Tab-local public inputs exceed the bounded view",
        ));
    }
    Ok(())
}

fn mentions_input(value: &Value, inputs: &[String]) -> bool {
    match value {
        Value::Object(object) => {
            object
                .get("table")
                .and_then(Value::as_str)
                .is_some_and(|table| inputs.iter().any(|input| input == table))
                || object.values().any(|part| mentions_input(part, inputs))
        }
        Value::Array(parts) => parts.iter().any(|part| mentions_input(part, inputs)),
        _ => false,
    }
}

fn ordinary_steps(steps: &Value) -> bool {
    steps.as_array().is_some_and(|steps| {
        steps.iter().all(|step| match step["op"].as_str() {
            Some("put" | "delete" | "capture" | "require") => true,
            Some("if") => ordinary_steps(&step["then"]) && ordinary_steps(&step["else"]),
            _ => false,
        })
    })
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Transfer {
    relation: String,
    fallback: String,
}

fn restore_arguments(value: &mut Value, transfer: &Transfer) -> Result<usize> {
    if value["$"] == "arg" {
        if *value != json!({"$":"arg","name":"$session"}) {
            return Err(invalid());
        }
        let table = &transfer.relation;
        *value = json!({
            "$":"if",
            "test":{"$":"exists","table":table,"key":{"$":"actor"}},
            "then":{"$":"get","table":table,"key":{"$":"actor"},"field":"value"},
            "else":transfer.fallback,
        });
        return Ok(1);
    }
    match value {
        Value::Object(fields) => fields
            .values_mut()
            .map(|value| restore_arguments(value, transfer))
            .sum(),
        Value::Array(items) => items
            .iter_mut()
            .map(|value| restore_arguments(value, transfer))
            .sum(),
        _ => Ok(0),
    }
}

pub(super) fn verify_plan(
    plan: &Value,
    host: &Value,
    inputs: &[String],
    transfers: &std::collections::BTreeMap<String, Transfer>,
) -> Result<Value> {
    if plan.to_string().len() > 32_768
        || inputs.len() > 4
        || !inputs.windows(2).all(|pair| pair[0] < pair[1])
        || !plan.as_object().is_some_and(|object| {
            object.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "tables" | "initial" | "events" | "eventInputs" | "view"
                )
            })
        })
        || plan
            .get("initial")
            .is_some_and(|initial| *initial != json!({}))
    {
        return Err(invalid());
    }

    let tables = plan["tables"].as_object().ok_or_else(invalid)?;
    let mut durable = serde_json::Map::new();
    let mut views = serde_json::Map::new();
    for (name, table) in tables {
        if inputs.contains(name) {
            if table["read"] != "all"
                || table.get("appendOrder").is_some()
                || !table["fields"].as_object().is_some_and(|fields| {
                    (1..=16).contains(&fields.len())
                        && fields.values().all(|kind| {
                            matches!(kind.as_str(), Some("string" | "boolean" | "integer"))
                        })
                })
            {
                return Err(invalid());
            }
            durable.insert(name.clone(), table.clone());
            views.insert(
                name.clone(),
                json!({"$":"rows","table":name,
                "sort":[{"field":"$key"}],"limit":INPUT_ROWS + 1}),
            );
        } else if table["read"] != "self"
            || table["write"] != "self"
            || table.get("appendOrder").is_some()
            || !matches!(
                table["fields"]["value"].as_str(),
                Some("string" | "boolean" | "integer")
            )
            || table["fields"]
                .as_object()
                .is_none_or(|fields| fields.len() != 1)
        {
            return Err(invalid());
        }
    }
    if durable.len() != inputs.len() || !(1..=16).contains(&(tables.len() - durable.len())) {
        return Err(invalid());
    }

    let local = plan["events"].as_object().ok_or_else(invalid)?;
    if local.is_empty()
        || local.len() > 32
        || local.values().any(|steps| {
            mentions_input(steps, inputs)
                || !steps.as_array().is_some_and(|steps| {
                    steps.len() <= 16
                        && steps.iter().all(|step| {
                            step["op"] == "require"
                                || step["op"] == "put" && step["key"] == json!({"$":"actor"})
                        })
                })
        })
    {
        return Err(invalid());
    }

    if inputs.is_empty() {
        if !transfers.is_empty() || *host != json!({"tables":{},"events":{},"view":{}}) {
            return Err(invalid());
        }
        return Ok(plan.clone());
    }

    let host_events = host["events"].as_object().ok_or_else(invalid)?;
    if host["tables"] != Value::Object(durable)
        || host["view"] != Value::Object(views)
        || host_events
            .keys()
            .any(|name| local.contains_key(name) != transfers.contains_key(name))
        || !host_events.values().all(ordinary_steps)
    {
        return Err(invalid());
    }
    let mut combined = plan.clone();
    combined["initial"] = host["initial"].clone();
    let mut events = host_events.clone();
    for (verb, transfer) in transfers {
        let table = &transfer.relation;
        if inputs.contains(table)
            || tables
                .get(table)
                .is_none_or(|schema| schema["fields"]["value"] != "string")
            || transfer.fallback.len() > 4096
            || local.get(verb)
                != Some(&json!([{
                    "op":"put", "table":table, "key":{"$":"actor"}, "fields":{"value":""},
                }]))
            || host["eventInputs"].get(verb).is_some()
            || plan["eventInputs"].get(verb).is_some()
        {
            return Err(invalid());
        }
        let steps = events.get_mut(verb).ok_or_else(invalid)?;
        if restore_arguments(steps, transfer)? == 0 {
            return Err(invalid());
        }
        steps
            .as_array_mut()
            .ok_or_else(invalid)?
            .extend(local[verb].as_array().ok_or_else(invalid)?.clone());
    }
    combined["events"] = Value::Object(
        local
            .iter()
            .filter(|(name, _)| !transfers.contains_key(*name))
            .map(|(name, steps)| (name.clone(), steps.clone()))
            .chain(events)
            .collect(),
    );
    if let Some(arguments) = host.get("eventInputs").and_then(Value::as_object) {
        if combined.get("eventInputs").is_none() {
            combined["eventInputs"] = json!({});
        }
        combined["eventInputs"]
            .as_object_mut()
            .ok_or_else(invalid)?
            .extend(arguments.clone());
    }
    Ok(combined)
}

pub(super) fn verify_display(
    display: &Value,
    local: &Value,
    mixed: bool,
    transfers: &std::collections::BTreeMap<String, Transfer>,
) -> Result<()> {
    let mut local = local.as_object().ok_or_else(invalid)?.clone();
    for verb in transfers.keys() {
        local.remove(verb);
    }
    let local = Value::Object(local);
    fn plain(value: &Value) -> bool {
        !value.is_object() && !value.is_array()
    }

    fn passive(
        nodes: &Value,
        local: &Value,
        dynamic: bool,
        inside_durable_form: bool,
        mixed: bool,
    ) -> bool {
        nodes.as_array().is_some_and(|nodes| {
            nodes
                .iter()
                .all(|node| passive_node(node, local, dynamic, inside_durable_form, mixed))
        })
    }

    fn passive_node(
        node: &Value,
        local: &Value,
        dynamic: bool,
        inside_durable_form: bool,
        mixed: bool,
    ) -> bool {
        let Some(fields) = node.as_object() else {
            return !node.is_array();
        };
        if let Some(tag) = node["tag"].as_str() {
            let mut durable_form = inside_durable_form;
            if let Some(action) = node.get("action") {
                if mixed
                    && !action.as_object().is_some_and(|action| {
                        action.len() == 2
                            && action.contains_key("verb")
                            && action.contains_key("args")
                    })
                {
                    return false;
                }
                let Some(verb) = action["verb"].as_str() else {
                    return false;
                };
                if inside_durable_form {
                    return false;
                }
                if local.get(verb).is_none() {
                    // Durable arguments are explicit form input and fixed literals.
                    if dynamic
                        || !action["args"]
                            .as_object()
                            .is_some_and(|args| args.values().all(plain))
                    {
                        return false;
                    }
                    durable_form = tag == "form";
                }
            }
            matches!(
                tag,
                "section"
                    | "div"
                    | "h2"
                    | "h3"
                    | "p"
                    | "span"
                    | "strong"
                    | "label"
                    | "form"
                    | "input"
                    | "textarea"
                    | "button"
                    | "ol"
                    | "li"
            ) && fields.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "tag" | "attrs" | "children" | "action" | "field"
                )
            }) && node["attrs"].as_object().is_some_and(|attrs| {
                attrs.iter().all(|(name, value)| {
                    plain(value)
                        && (!mixed
                            || name.starts_with("aria-")
                            || matches!(
                                name.as_str(),
                                "id" | "class"
                                    | "role"
                                    | "type"
                                    | "name"
                                    | "value"
                                    | "required"
                                    | "disabled"
                                    | "placeholder"
                                    | "min"
                                    | "max"
                                    | "step"
                                    | "autocomplete"
                            ))
                })
            }) && passive(&node["children"], local, dynamic, durable_form, mixed)
        } else if inside_durable_form {
            false
        } else if fields.contains_key("test") {
            fields.len() == 3
                && passive(&node["yes"], local, true, false, mixed)
                && passive(&node["no"], local, true, false, mixed)
        } else if fields.contains_key("rows") {
            fields.len() == 3
                && node["key"] == "$key"
                && node["rows"]
                    .as_object()
                    .is_some_and(|rows| rows.len() == 1 && node["rows"]["slot"].is_string())
                && passive_node(&node["item"], local, true, false, mixed)
        } else {
            fields.len() == 1 && node["slot"].is_string()
        }
    }

    if !display.as_object().is_some_and(|object| {
        object.keys().all(|key| {
            matches!(
                key.as_str(),
                "title" | "verbs" | "template" | "sourceModules" | "debug"
            )
        })
    }) || !passive(&display["template"], &local, false, false, mixed)
    {
        return Err(invalid());
    }
    Ok(())
}
