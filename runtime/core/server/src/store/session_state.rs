//! Keeps tab-local scalar plans out of every durable event path.

use serde_json::{Value, json};

use crate::{Failure, Result};

fn invalid() -> Failure {
    Failure::new(409, "Install a plain tab-local scalar plan")
}

pub(super) fn verify_plan(plan: &Value) -> Result<()> {
    if plan.to_string().len() > 32_768
        || !plan.as_object().is_some_and(|object| {
            object
                .keys()
                .all(|key| matches!(key.as_str(), "tables" | "initial" | "events" | "view"))
        })
        || plan
            .get("initial")
            .is_some_and(|initial| *initial != json!({}))
        || !plan["tables"].as_object().is_some_and(|tables| {
            !tables.is_empty()
                && tables.len() <= 16
                && tables.values().all(|table| {
                    table["read"] == "self"
                        && table["write"] == "self"
                        && table.get("appendOrder").is_none()
                        && matches!(
                            table["fields"]["value"].as_str(),
                            Some("string" | "boolean" | "integer")
                        )
                        && table["fields"]
                            .as_object()
                            .is_some_and(|fields| fields.len() == 1)
                })
        })
        || !plan["events"].as_object().is_some_and(|events| {
            !events.is_empty()
                && events.len() <= 32
                && events.values().all(|steps| {
                    steps.as_array().is_some_and(|steps| {
                        steps.len() <= 16
                            && steps.iter().all(|step| {
                                step["op"] == "require"
                                    || step["op"] == "put" && step["key"] == json!({"$":"actor"})
                            })
                    })
                })
        })
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn verify_display(display: &Value) -> Result<()> {
    fn passive(nodes: &Value) -> bool {
        nodes.as_array().is_some_and(|nodes| {
            nodes.iter().all(|node| {
                let Some(fields) = node.as_object() else {
                    return !node.is_array();
                };
                if let Some(tag) = node["tag"].as_str() {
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
                    ) && fields.keys().all(|key| {
                        matches!(
                            key.as_str(),
                            "tag" | "attrs" | "children" | "action" | "field"
                        )
                    }) && node["attrs"].as_object().is_some_and(|attrs| {
                        attrs
                            .values()
                            .all(|attribute| !attribute.is_object() && !attribute.is_array())
                    }) && passive(&node["children"])
                } else if fields.contains_key("test") {
                    fields.len() == 3 && passive(&node["yes"]) && passive(&node["no"])
                } else {
                    fields.len() == 1 && node["slot"].is_string()
                }
            })
        })
    }

    if !display.as_object().is_some_and(|object| {
        object.keys().all(|key| {
            matches!(
                key.as_str(),
                "title" | "verbs" | "template" | "sourceModules" | "debug"
            )
        })
    }) || !passive(&display["template"])
    {
        return Err(invalid());
    }
    Ok(())
}
