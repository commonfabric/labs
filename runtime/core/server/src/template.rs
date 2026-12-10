//! Validates the bounded DOM descriptor stored with a compiled-row artifact.

use crate::{Failure, Result};
use serde_json::{Map, Value};

const TAGS: &[&str] = &[
    "a", "article", "button", "div", "form", "h2", "h3", "input", "label", "li", "ol", "option",
    "p", "section", "select", "span", "textarea",
];
const ATTRS: &[&str] = &[
    "class",
    "id",
    "type",
    "href",
    "name",
    "value",
    "disabled",
    "required",
    "maxlength",
    "role",
];

fn invalid() -> Failure {
    Failure::new(
        409,
        "The compiled template has unsupported or unbounded bindings",
    )
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_$-".contains(&byte))
        && !matches!(name, "__proto__" | "constructor" | "prototype")
}

fn only(object: &Map<String, Value>, keys: &[&str]) -> bool {
    object.keys().all(|key| keys.contains(&key.as_str()))
}

fn slot(value: &Value) -> Option<&str> {
    let object = value.as_object()?;
    (object.len() == 1)
        .then(|| object.get("slot")?.as_str())
        .flatten()
}

fn local_link(value: &Value) -> bool {
    if let Some(text) = value.as_str() {
        return text.starts_with('#');
    }
    match value["op"].as_str() {
        Some("add") => local_link(&value["args"][0]),
        Some("if") => local_link(&value["args"][1]) && local_link(&value["args"][2]),
        _ => false,
    }
}

struct Validator<'a> {
    remaining: usize,
    plan: &'a Value,
    display: &'a Value,
}

impl Validator<'_> {
    fn value(&mut self, value: &Value, depth: usize, row: bool, matching: bool) -> Result<()> {
        if self.remaining == 0 || depth == 24 {
            return Err(invalid());
        }
        self.remaining -= 1;
        if let Some(object) = value.as_object() {
            if object.len() == 1 {
                if let Some(name) = slot(value) {
                    if safe_name(name) && (row || self.plan["view"].get(name).is_some()) {
                        return Ok(());
                    }
                } else if let Some(name) = value["root"].as_str() {
                    if row && safe_name(name) && self.plan["view"].get(name).is_some() {
                        return Ok(());
                    }
                } else if let Some(name) = value["match"].as_str() {
                    if matching && safe_name(name) {
                        return Ok(());
                    }
                } else if value["index"] == true && row {
                    return Ok(());
                }
            }
            if let Some(operation) = value["op"].as_str() {
                let arity = match operation {
                    "not" => 1,
                    "and" | "eq" | "add" | "coalesce" | "get" => 2,
                    "if" => 3,
                    "some" if !matching && only(object, &["op", "array", "test"]) => {
                        let array = &value["array"];
                        if slot(array).is_none() && array["root"].as_str().is_none() {
                            return Err(invalid());
                        }
                        self.value(array, depth + 1, row, false)?;
                        return self.value(&value["test"], depth + 1, row, true);
                    }
                    _ => return Err(invalid()),
                };
                if !only(object, &["op", "args"]) {
                    return Err(invalid());
                }
                let args = value["args"]
                    .as_array()
                    .filter(|args| args.len() == arity)
                    .ok_or_else(invalid)?;
                if operation == "get" && !args[1].as_str().is_some_and(safe_name) {
                    return Err(invalid());
                }
                for arg in args {
                    self.value(arg, depth + 1, row, matching)?;
                }
                return Ok(());
            }
        } else if value.is_null()
            || value.is_boolean()
            || value.is_number()
            || value.as_str().is_some_and(|text| text.len() <= 4096)
        {
            return Ok(());
        }
        Err(invalid())
    }

    fn list(&mut self, value: &Value, depth: usize, row: bool) -> Result<()> {
        for node in value.as_array().ok_or_else(invalid)? {
            self.node(node, depth, row)?;
        }
        Ok(())
    }

    fn node(&mut self, node: &Value, depth: usize, row: bool) -> Result<()> {
        if self.remaining == 0 || depth == 24 {
            return Err(invalid());
        }
        self.remaining -= 1;
        let Some(object) = node.as_object() else {
            return self.value(node, depth, row, false);
        };
        if let Some(rows) = object.get("rows") {
            if row
                || !only(object, &["rows", "key", "item"])
                || node["key"] != "$key"
                || slot(rows).is_none()
            {
                return Err(invalid());
            }
            self.value(rows, depth, row, false)?;
            return self.node(&node["item"], depth + 1, true);
        }
        if let Some(test) = object.get("test") {
            if !only(object, &["test", "yes", "no"]) {
                return Err(invalid());
            }
            self.value(test, depth, row, false)?;
            self.list(&node["yes"], depth + 1, row)?;
            return self.list(&node["no"], depth + 1, row);
        }
        let Some(tag) = node["tag"].as_str() else {
            return self.value(node, depth, row, false);
        };
        if !TAGS.contains(&tag) || !only(object, &["tag", "attrs", "children", "action", "field"]) {
            return Err(invalid());
        }
        let attrs = node["attrs"].as_object().ok_or_else(invalid)?;
        if attrs.len() > 24 {
            return Err(invalid());
        }
        for (name, value) in attrs {
            let attr_suffix = name
                .strip_prefix("aria-")
                .or_else(|| name.strip_prefix("data-"));
            let custom = attr_suffix.is_some_and(|suffix| {
                !suffix.is_empty()
                    && suffix.len() < 64
                    && suffix
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
            });
            if !ATTRS.contains(&name.as_str()) && !custom {
                return Err(invalid());
            }
            self.value(value, depth, row, false)?;
            if name == "href" && !local_link(value) {
                return Err(invalid());
            }
        }
        if let Some(field) = object.get("field")
            && (!matches!(tag, "input" | "textarea")
                || field != &node["attrs"]["name"]
                || !field.as_str().is_some_and(safe_name))
        {
            return Err(invalid());
        }
        if let Some(action) = object.get("action") {
            let spec = action.as_object().ok_or_else(invalid)?;
            let verb = action["verb"]
                .as_str()
                .filter(|verb| safe_name(verb) && self.plan["events"].get(verb).is_some())
                .ok_or_else(invalid)?;
            if !matches!(tag, "button" | "form")
                || (tag == "button" && node["attrs"]["type"] != "button")
                || !only(spec, &["verb", "args"])
            {
                return Err(invalid());
            }
            let args = action["args"].as_object().ok_or_else(invalid)?;
            let signature = self.display["verbs"][verb]["args"]
                .as_object()
                .ok_or_else(invalid)?;
            if args.len() > 32 {
                return Err(invalid());
            }
            for (name, value) in args {
                if !safe_name(name) || !signature.contains_key(name) {
                    return Err(invalid());
                }
                self.value(value, depth, row, false)?;
            }
        }
        self.list(&node["children"], depth + 1, row)
    }
}

pub(crate) fn check_display(display: &Value, plan: &Value) -> Result<()> {
    let Some(template) = display.get("template") else {
        return Ok(());
    };
    Validator {
        remaining: 1024,
        plan,
        display,
    }
    .list(template, 0, false)
}

#[cfg(test)]
mod tests {
    use super::check_display;
    use serde_json::json;

    #[test]
    fn refuses_unverified_elements_foreign_links_and_nonexported_events() {
        let plan = json!({"view":{"count":1},"events":{"run":[]}});
        for node in [
            json!({"tag":"script","attrs":{},"children":[]}),
            json!({"tag":"a","attrs":{"href":"https://external.invalid"},"children":[]}),
            json!({"tag":"p","attrs":{},"children":[{"slot":"missing"}]}),
            json!({"tag":"button","attrs":{"type":"button"},"children":[],"action":{"verb":"missing","args":{}}}),
        ] {
            assert!(check_display(&json!({"template":[node]}), &plan).is_err());
        }
        assert!(
            check_display(
                &json!({
                    "template":[{"tag":"p","attrs":{},"children":[{"slot":"count"}]}]
                }),
                &plan
            )
            .is_ok()
        );
    }

    #[test]
    fn local_links_and_nested_values_are_validated_in_their_lexical_scope() {
        let plan = json!({"view":{"profile":null,"rooms":[]},"events":{}});
        let label = json!({"op":"coalesce","args":[
            {"op":"get","args":[{"root":"profile"},"name"]},""
        ]});
        let href = json!({"op":"add","args":["#fabrichat?instance=",{"slot":"$key"}]});
        let template = |href, label| {
            json!({"template":[{
                "rows":{"slot":"rooms"},"key":"$key",
                "item":{"tag":"a","attrs":{"href":href},"children":[label]}
            }]})
        };
        assert!(check_display(&template(href.clone(), label), &plan).is_ok());
        assert!(check_display(&template(json!({"slot":"$key"}), json!("Link")), &plan).is_err());
        assert!(check_display(&template(href, json!({"match":"name"})), &plan).is_err());
    }

    #[test]
    fn refuses_unbounded_template_descriptions() {
        let plan = json!({});
        assert!(check_display(&json!({"template":vec![json!("text");1_025]}), &plan).is_err());
        let mut nested = json!("label");
        for _ in 0..24 {
            nested = json!({"tag":"div","attrs":{},"children":[nested]});
        }
        assert!(check_display(&json!({"template":[nested]}), &plan).is_err());
    }
}
