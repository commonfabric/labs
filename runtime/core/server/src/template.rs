//! Validates the bounded DOM descriptor stored with a compiled-row artifact.

use crate::{Failure, Result};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const TAGS: &[&str] = &[
    "a",
    "article",
    "button",
    "cf-button",
    "cf-checkbox",
    "cf-input",
    "details",
    "div",
    "form",
    "h2",
    "h3",
    "input",
    "label",
    "li",
    "ol",
    "option",
    "p",
    "section",
    "select",
    "span",
    "summary",
    "textarea",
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
    "max",
    "role",
    "target",
    "rel",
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

fn projected(name: &str, presentation: &str, row: bool) -> bool {
    let fields: &[&str] = match (presentation, row) {
        ("fabrichat", false) => &[
            "hasFileDirectory",
            "room",
            "hasMessages",
            "threads",
            "messageLabel",
            "threadPanel",
            "messageEdits",
            "selectedMessageEdits",
        ],
        ("fabrichat", true) => &[
            "$key",
            "author",
            "issuer",
            "shortAuthor",
            "memberLabel",
            "memberInitials",
            "ownMessage",
            "text",
            "replyLabel",
            "alsoToMain",
            "rootKey",
            "opened",
            "replies",
            "threadPreview",
            "canEdit",
            "edited",
            "editing",
            "reactionOpen",
            "reactionChoices",
            "reactions",
            "messageId",
            "emoji",
            "own",
            "label",
            "display",
        ],
        ("topics", false) => &[
            "searching",
            "searchNotice",
            "topicNotice",
            "detailScreen",
            "searchQuery",
            "emptyNotice",
            "hasTopics",
            "moreCards",
            "fewerCards",
            "rows",
            "detail",
        ],
        ("topics", true) => &[
            "$key",
            "title",
            "body",
            "references",
            "choices",
            "hasReferences",
            "canReference",
            "label",
            "selected",
            "badge",
            "cardTitle",
            "routeNumber",
            "snippet",
            "cardMeta",
            "heading",
            "byline",
            "canEdit",
            "hasDiscussion",
            "canComment",
            "comments",
            "commentBody",
            "commentAuthor",
            "commentTime",
            "commentId",
            "commentTopicId",
            "canManage",
            "editLabel",
            "archiveLinks",
            "linkLabel",
            "kind",
            "linkByline",
            "canRetractLink",
            "linkTopicId",
            "linkId",
            "moreWebLinks",
            "canAddLink",
            "safeUrl",
            "hasWebUrl",
            "backlinks",
            "hasBacklinks",
            "moreBacklinks",
            "moreMentions",
            "bodyParts",
            "hasBodyParts",
            "text",
            "link",
        ],
        _ => &[],
    };
    fields.contains(&name)
}

fn local_action(
    presentation: Option<&str>,
    tag: &str,
    verb: &str,
    args: &Map<String, Value>,
) -> bool {
    match (presentation, tag, verb) {
        (
            Some("fabrichat"),
            "button",
            "toggleReply" | "toggleReactionPicker" | "toggleMessageEditor",
        )
        | (Some("topics"), "button", "openTopic") => args.len() == 1 && args.contains_key("row"),
        (Some("topics"), "form", "searchTopics") => only(args, &["query"]),
        (Some("topics"), "button", "clearTopicSearch" | "showMoreCards" | "showFewerCards") => {
            args.is_empty()
        }
        _ => false,
    }
}

struct Validator<'a> {
    remaining: usize,
    stream_bindings: BTreeSet<&'a str>,
    plan: &'a Value,
    display: &'a Value,
    presentation: Option<&'a str>,
    trusted_item_context: bool,
    text_form: Option<&'a str>,
    record: Option<&'a Map<String, Value>>,
    children: BTreeMap<String, ChildBinding>,
    root_collection: Option<&'a str>,
    search_hit: bool,
    item_child_fields: Option<BTreeMap<&'a str, &'static str>>,
    item_children_seen: bool,
    item_source_modes: BTreeMap<(&'a str, &'a str), bool>,
    search_fields: Option<&'a Map<String, Value>>,
    child_inputs: Option<&'a Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChildBinding {
    pub(crate) site: String,
    pub(crate) site_id: [u8; 32],
    pub(crate) site_path: Option<[String; 3]>,
    pub(crate) collection: String,
    pub(crate) table: String,
    pub(crate) owner: String,
    pub(crate) filter: Map<String, Value>,
    pub(crate) state: Option<ChildState>,
    pub(crate) parent: Option<ChildParent>,
    pub(crate) reference: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChildParent {
    pub(crate) collection: String,
    pub(crate) table: String,
    pub(crate) filter: Map<String, Value>,
    pub(crate) field: String,
    pub(crate) placement: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChildState {
    pub(crate) relation: String,
    pub(crate) defaults: Map<String, Value>,
    pub(crate) per_user: bool,
}

pub(crate) fn child_site_id(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return None;
    }
    let mut id = [0; 32];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(id)
}

fn legacy_child_site(site: &str, verb: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"cf-fixture-child-binding/v1\0");
    hash.update(site.as_bytes());
    hash.update([0]);
    hash.update(verb.as_bytes());
    hash.finalize().into()
}

/// State and identity are shared by all verbs at one verified application.
pub(crate) fn child_occurrences(
    bindings: &BTreeMap<String, ChildBinding>,
) -> impl Iterator<Item = &ChildBinding> {
    let mut sites = BTreeSet::new();
    bindings
        .values()
        .filter(move |binding| sites.insert(&binding.site))
}

impl ChildBinding {
    pub(crate) fn same_owner_binding(&self, prior: &Self) -> bool {
        self.site == prior.site
            && self.site_id == prior.site_id
            && self.collection == prior.collection
            && self.table == prior.table
            && self.owner == prior.owner
            && self.filter == prior.filter
            && self.state == prior.state
            && self.parent == prior.parent
            && self.reference == prior.reference
    }
}

fn aggregate_argument(shape: &Value) -> bool {
    matches!(shape["type"].as_str(), Some("record" | "tagged" | "array"))
}

fn primitive_field(value: &Value, field: &Value) -> bool {
    match field.as_str() {
        Some("boolean") => value.is_boolean(),
        Some("string") => value.as_str().is_some_and(|text| text.len() <= 4096),
        Some("integer") => value
            .as_i64()
            .is_some_and(|value| value.unsigned_abs() <= 9_007_199_254_740_991),
        _ => false,
    }
}

fn states_written(steps: &Value, relation: &str) -> bool {
    steps
        .as_array()
        .into_iter()
        .flatten()
        .any(|step| match step["op"].as_str() {
            Some("put" | "delete") => step["table"] == relation,
            Some("each" | "eachInput") => states_written(&step["steps"], relation),
            Some("if") => {
                states_written(&step["then"], relation) || states_written(&step["else"], relation)
            }
            _ => false,
        })
}

fn uses_relation(node: &Value, relation: &str) -> bool {
    if let Some(fields) = node.as_object() {
        node["table"] == relation || fields.values().any(|value| uses_relation(value, relation))
    } else {
        node.as_array()
            .is_some_and(|items| items.iter().any(|value| uses_relation(value, relation)))
    }
}

pub(crate) fn child_verbs(child: &Value) -> Result<Vec<&str>> {
    let first = child["verb"]
        .as_str()
        .filter(|name| safe_name(name))
        .ok_or_else(invalid)?;
    let mut verbs = vec![first];
    if let Some(additional) = child.get("additionalVerbs") {
        let additional = additional
            .as_array()
            .filter(|items| (1..=7).contains(&items.len()))
            .ok_or_else(invalid)?;
        if child.get("siteId").is_none() {
            return Err(invalid());
        }
        for value in additional {
            let name = value
                .as_str()
                .filter(|name| safe_name(name))
                .ok_or_else(invalid)?;
            if verbs.contains(&name) {
                return Err(invalid());
            }
            verbs.push(name);
        }
    }
    Ok(verbs)
}

fn keyed_projection(value: &Value) -> bool {
    match value["$"].as_str() {
        Some("rows") => value["project"]
            .as_array()
            .is_some_and(|fields| fields.iter().any(|field| field == "$key")),
        Some("sort") => keyed_projection(&value["rows"]),
        Some("map") => {
            value["value"]["$key"]["$"] == "item"
                && value["value"]["$key"]["field"] == "$key"
                && keyed_projection(&value["rows"])
        }
        _ => false,
    }
}

fn placement_writes(steps: &Value, table: &str, field: &str, placement: &str) -> bool {
    steps.as_array().into_iter().flatten().all(|step| {
        if step["op"] == "if" {
            return placement_writes(&step["then"], table, field, placement)
                && placement_writes(&step["else"], table, field, placement);
        }
        if matches!(step["op"].as_str(), Some("each" | "eachInput")) {
            return !states_written(&step["steps"], table);
        }
        if step["op"] != "put" || step["table"] != table {
            return true;
        }
        let fields = &step["fields"];
        match (fields.get(field), fields.get(placement)) {
            (None, None) => true,
            (Some(_), Some(site)) => site == &serde_json::json!({"$":"eventId"}),
            _ => false,
        }
    })
}

// A parent can only be created at a fresh request-derived key. Updates use
// a stable event argument and must first prove that the parent still exists.
fn parent_lifetime(steps: &Value, table: &str) -> bool {
    let mut written = false;
    let mut existing = Vec::new();
    for step in steps.as_array().into_iter().flatten() {
        if (step["op"] == "if"
            && (states_written(&step["then"], table) || states_written(&step["else"], table)))
            || (matches!(step["op"].as_str(), Some("each" | "eachInput"))
                && states_written(&step["steps"], table))
        {
            return false;
        }
        let key = &step["key"];
        if step["op"] == "require"
            && step.get("when").is_none()
            && step["test"]["$"] == "exists"
            && step["test"]["table"] == table
            && step["test"]["key"]["$"] == "arg"
        {
            existing.push(&step["test"]["key"]);
        }
        if step["table"] == table && matches!(step["op"].as_str(), Some("put" | "delete")) {
            if written
                || step["op"] == "put"
                    && !existing.contains(&key)
                    && *key
                        != serde_json::json!({"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]})
            {
                return false;
            }
            written = true;
        }
    }
    true
}

fn parent_binding(
    plan: &Value,
    parent: &str,
    collection: &str,
    node: &Value,
) -> Result<ChildParent> {
    let field = node["parentField"]
        .as_str()
        .filter(|name| safe_name(name))
        .ok_or_else(invalid)?;
    let placement = node["placementField"]
        .as_str()
        .filter(|name| safe_name(name) && *name != field)
        .ok_or_else(invalid)?;
    let projection = &plan["view"][parent];
    let table = projection["table"]
        .as_str()
        .filter(|name| safe_name(name))
        .ok_or_else(invalid)?;
    let leaf = &plan["view"][collection];
    let leaf_table = leaf["table"]
        .as_str()
        .filter(|name| safe_name(name))
        .ok_or_else(invalid)?;
    let fields = &plan["tables"][leaf_table]["fields"];
    if parent == collection
        || table == leaf_table
        || projection["$"] != "rows"
        || !projection
            .as_object()
            .is_some_and(|row| only(row, &["$", "table", "project", "sort", "where"]))
        || !keyed_projection(projection)
        || plan["tables"][table]["read"] != "all"
        || fields[field] != "string"
        || fields[placement] != "string"
        || !leaf["project"].as_array().is_some_and(|project| {
            project.iter().any(|column| column == field)
                && project.iter().any(|column| column == placement)
        })
        || plan["initial"].get(leaf_table).is_some()
        || plan["initial"].get(table).is_some()
        || !plan["events"].as_object().is_some_and(|verbs| {
            verbs.values().all(|steps| {
                parent_lifetime(steps, table)
                    && placement_writes(steps, leaf_table, field, placement)
            })
        })
    {
        return Err(invalid());
    }
    let filter = match projection.get("where") {
        None => Map::new(),
        Some(value) => value
            .as_object()
            .filter(|fields| {
                fields.iter().all(|(name, value)| {
                    safe_name(name)
                        && primitive_field(value, &plan["tables"][table]["fields"][name])
                })
            })
            .ok_or_else(invalid)?
            .clone(),
    };
    Ok(ChildParent {
        collection: parent.into(),
        table: table.into(),
        filter,
        field: field.into(),
        placement: placement.into(),
    })
}

fn child_binding(
    plan: &Value,
    display: &Value,
    collection: &str,
    child: &Value,
    verb: &str,
    siblings: &[&str],
    parent: Option<ChildParent>,
) -> Result<ChildBinding> {
    let info = child.as_object().ok_or_else(invalid)?;
    let identifier = |key| {
        child[key]
            .as_str()
            .filter(|name| safe_name(name))
            .ok_or_else(invalid)
    };
    let site = identifier("site")?;
    let owner = identifier("owner")?;
    let (site_id, site_path) = match (child.get("siteId"), child.get("path")) {
        (None, None) => (legacy_child_site(site, verb), None),
        (Some(site_id), Some(path)) => {
            let id = site_id
                .as_str()
                .and_then(child_site_id)
                .ok_or_else(invalid)?;
            let path: [String; 3] = serde_json::from_value(path.clone()).map_err(|_| invalid())?;
            if path[0] != collection
                || !safe_name(&path[2])
                || path[1] != "."
                    && (!path[1].ends_with(".child.tsx")
                        || display["sourceModules"][&path[1]].as_str().is_none())
            {
                return Err(invalid());
            }
            (id, Some(path))
        }
        _ => return Err(invalid()),
    };
    let projection = &plan["view"][collection];
    let table = projection["table"]
        .as_str()
        .filter(|name| safe_name(name))
        .ok_or_else(invalid)?;
    let filter = if let Some(filter) = projection.get("where") {
        let fields = filter.as_object().ok_or_else(invalid)?;
        if fields.iter().any(|(name, value)| {
            !safe_name(name) || !primitive_field(value, &plan["tables"][table]["fields"][name])
        }) {
            return Err(invalid());
        }
        fields.clone()
    } else {
        Map::new()
    };
    let projected = projection["project"].as_array().ok_or_else(invalid)?;
    let state = if let Some(state) = child.get("state") {
        let object = state.as_object().ok_or_else(invalid)?;
        let relation = state["relation"]
            .as_str()
            .filter(|name| safe_name(name) && *name != table)
            .ok_or_else(invalid)?;
        let defaults = state["defaults"].as_object().ok_or_else(invalid)?;
        let per_user = match state.get("perUser") {
            None => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(invalid()),
        };
        let spec = &plan["tables"][relation];
        let fields = spec["fields"].as_object().ok_or_else(invalid)?;
        if !only(object, &["relation", "defaults", "perUser"])
            || defaults.is_empty()
            || defaults.len() > 32
            || fields.len() != defaults.len() + 1 + usize::from(per_user)
            || fields.get("issuer") != Some(&Value::from("string"))
            || per_user && (fields["ownerId"] != "string" || defaults.contains_key("ownerId"))
            || spec["read"] != "issuer"
            || spec["write"] != "issuer"
            || plan["initial"].get(relation).is_some()
            || per_user && uses_relation(&plan["view"], relation)
            || defaults.iter().any(|(field, value)| {
                !safe_name(field)
                    || field.starts_with('$')
                    || field == "issuer"
                    || projected.iter().any(|name| name == field)
                    || !primitive_field(value, &spec["fields"][field])
            })
            || plan["events"]
                .as_object()
                .ok_or_else(invalid)?
                .iter()
                .any(|(name, steps)| {
                    !siblings.contains(&name.as_str())
                        && if per_user {
                            uses_relation(steps, relation)
                        } else {
                            states_written(steps, relation)
                        }
                })
        {
            return Err(invalid());
        }
        Some(ChildState {
            relation: relation.into(),
            defaults: defaults.clone(),
            per_user,
        })
    } else {
        None
    };
    let reference = if let Some(references) = child.get("referenceVerbs") {
        let references = references.as_array().ok_or_else(invalid)?;
        let names = references
            .iter()
            .map(Value::as_str)
            .collect::<Option<BTreeSet<_>>>()
            .ok_or_else(invalid)?;
        if site_path.is_none()
            || state.is_some()
            || parent.is_some()
            || names.is_empty()
            || names.len() != references.len()
            || names.iter().any(|name| !siblings.contains(name))
        {
            return Err(invalid());
        }
        names.contains(verb)
    } else {
        false
    };
    let destination = state.as_ref().map_or(table, |state| &state.relation);
    let [write] = plan["events"][verb]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(invalid)?
    else {
        return Err(invalid());
    };
    let key = serde_json::json!({"$":"arg","name":owner});
    let per_user = state.as_ref().is_some_and(|state| state.per_user);
    let state_key = if per_user {
        serde_json::json!({"$":"key","parts":[{"$":"actor"},key]})
    } else {
        key.clone()
    };
    if parent.is_some() && (!per_user || site_path.is_none()) {
        return Err(invalid());
    }
    let expected_read = if per_user { "all" } else { "issuer" };
    let signature = display["verbs"][verb]["args"]
        .as_object()
        .ok_or_else(invalid)?;
    if !only(
        info,
        &[
            "site",
            "siteId",
            "path",
            "collection",
            "verb",
            "additionalVerbs",
            "referenceVerbs",
            "inputTypes",
            "owner",
            "state",
        ],
    ) || child["collection"] != collection
        || projection["$"] != "rows"
        || !projection
            .as_object()
            .is_some_and(|p| only(p, &["$", "table", "project", "sort", "where"]))
        || !projection["project"].as_array().is_some_and(|fields| {
            fields.iter().any(|field| field == "$key")
                && !fields.iter().any(|field| field == "$childBindings")
        })
        || plan["tables"][table]["read"] != expected_read
        || plan["tables"][table]["write"] != "issuer"
        || signature
            .get(owner)
            .is_none_or(|arg| arg["type"] != "string" || arg["required"] != true)
        || write["op"] != "put"
        || write["table"] != destination
        || write["key"] != state_key
        || !write
            .as_object()
            .is_some_and(|put| only(put, &["op", "table", "key", "fields"]))
    {
        return Err(invalid());
    }
    let fields = write["fields"].as_object().ok_or_else(invalid)?;
    let referenced_field = if reference {
        if fields.len() != 1 {
            return Err(invalid());
        }
        let (field, value) = fields.iter().next().ok_or_else(invalid)?;
        let kind = &plan["tables"][table]["fields"][field];
        if field == "issuer" || !matches!(kind.as_str(), Some("boolean" | "integer" | "string")) {
            return Err(invalid());
        }
        let read = serde_json::json!({"$":"get","table":table,"key":key,"field":field});
        let valid_arg = |value: &Value| {
            value.as_object().is_some_and(|object| {
                only(object, &["$", "name"])
                    && value["$"] == "arg"
                    && value["name"].as_str().is_some_and(|name| {
                        name != owner
                            && signature.get(name).is_some_and(|argument| {
                                argument["required"] == true && &argument["type"] == kind
                            })
                    })
            })
        };
        let toggles = || {
            kind == "boolean" && *value == serde_json::json!({"$":"eq","left":read,"right":false})
        };
        if !(primitive_field(value, kind) || *value == read || valid_arg(value) || toggles()) {
            return Err(invalid());
        }
        Some(field.clone())
    } else {
        None
    };
    if state.as_ref().is_some_and(|state| {
        fields.len() != state.defaults.len() + usize::from(per_user)
            || fields.keys().any(|field| {
                !(state.defaults.contains_key(field) || per_user && field == "ownerId")
            })
            || per_user && fields.get("ownerId") != Some(&key)
    }) {
        return Err(invalid());
    }
    for (field, value) in fields {
        if per_user && field == "ownerId" {
            continue;
        }
        if let Some(expression) = value.as_object() {
            match value["$"].as_str() {
                Some("eq") if reference => {}
                Some("arg")
                    if only(expression, &["$", "name"])
                        && value["name"]
                            .as_str()
                            .is_some_and(|arg| arg != owner && signature.contains_key(arg)) => {}
                Some("get") if only(expression, &["$", "table", "key", "field"]) => {
                    let source = value["table"].as_str().ok_or_else(invalid)?;
                    let column = value["field"]
                        .as_str()
                        .filter(|field| *field != "issuer")
                        .ok_or_else(invalid)?;
                    let current_state = source == destination && value["key"] == state_key;
                    let bound_input = per_user
                        && source == table
                        && value["key"] == key
                        && projected.iter().any(|field| field == column);
                    if !(current_state || bound_input)
                        || plan["tables"][source]["fields"].get(column).is_none()
                        || per_user
                            && plan["tables"][source]["fields"][column]
                                != plan["tables"][destination]["fields"][field]
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
        } else if value.is_array() {
            return Err(invalid());
        }
    }
    Ok(ChildBinding {
        site: site.into(),
        site_id,
        site_path,
        collection: collection.into(),
        table: table.into(),
        owner: owner.into(),
        filter,
        state,
        parent,
        reference: referenced_field,
    })
}

fn check_child_placement(
    value: &Value,
    children: &BTreeMap<String, ChildBinding>,
    inside: Option<&str>,
) -> Result<()> {
    if let Some(items) = value.as_array() {
        for item in items {
            check_child_placement(item, children, inside)?;
        }
    } else if let Some(object) = value.as_object() {
        if let Some(child) = object.get("child") {
            if inside.is_some() {
                return Err(invalid());
            }
            return check_child_placement(&value["item"], children, child["site"].as_str());
        }
        if let Some(action) = object.get("action") {
            let verb = action["verb"].as_str().ok_or_else(invalid)?;
            if let Some(site) = inside {
                let binding = children.get(verb).ok_or_else(invalid)?;
                if binding.site != site
                    || action.get("local").is_some()
                    || action["args"].get(&binding.owner).is_some()
                    || !matches!(
                        value["tag"].as_str(),
                        Some("button" | "cf-button" | "cf-checkbox")
                    )
                {
                    return Err(invalid());
                }
            } else if children.contains_key(verb) {
                return Err(invalid());
            }
        }
        for field in ["item", "children", "yes", "no"] {
            if let Some(child) = object.get(field) {
                check_child_placement(child, children, inside)?;
            }
        }
    }
    Ok(())
}

fn child_field_name(field: &str) -> bool {
    safe_name(field)
        && field.len() <= 64
        && field.as_bytes()[0].is_ascii_alphabetic()
        && field
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn base_search_field(field: &str) -> bool {
    matches!(
        field,
        "$key" | "title" | "body" | "excerpt" | "position" | "score" | "itemKey"
    )
}

fn supported_search_field(display: &Value, binding: &Value) -> bool {
    let Some([source, field, kind]) = binding.as_array().map(Vec::as_slice) else {
        return false;
    };
    if source.as_str().is_none()
        || field.as_str().is_none()
        || !matches!(kind.as_str(), Some("text" | "count" | "dateTime"))
    {
        return false;
    }
    let archive = &display["publicItemArchive"];
    let activity = &display["publicActivityWindow"];
    source == &archive["output"]
        && archive["summary"]["fields"]
            .as_array()
            .is_some_and(|fields| fields.contains(field))
        || source == &activity["output"]
            && (activity.get("clock").is_none() || activity.get("clockFields").is_some())
            && matches!(
                (field.as_str(), kind.as_str()),
                (Some("commentCount"), Some("count")) | (Some("lastActivityAt"), Some("dateTime"))
            )
}

impl<'a> Validator<'a> {
    fn item_fields(&self) -> Option<&[Value]> {
        if !matches!(
            self.display["publicItemRoute"].as_str(),
            Some("key" | "number")
        ) {
            return None;
        }
        self.display["publicRecordLookup"]["fields"]
            .as_array()
            .map(Vec::as_slice)
    }

    fn reference_window(&self) -> bool {
        let search = &self.display["publicSearchLookup"];
        let reference = &self.display["publicReferenceLookup"];
        self.item_fields().is_some()
            && search["window"].as_str().is_some()
            && search["window"] == reference["window"]
            && reference["fields"].as_array().is_some_and(|fields| {
                fields.contains(&search["title"]) && fields.contains(&search["position"])
            })
    }

    fn grouped_choices(&mut self, spec: &Value, depth: usize, row: bool) -> Result<()> {
        let object = spec.as_object().ok_or_else(invalid)?;
        let collection = spec["collection"]
            .as_str()
            .filter(|name| safe_name(name))
            .ok_or_else(invalid)?;
        let projection = &self.plan["view"][collection];
        let table = projection["table"].as_str().ok_or_else(invalid)?;
        let projected = projection["project"].as_array().ok_or_else(invalid)?;
        let fields = &self.plan["tables"][table]["fields"];
        let mut names = BTreeSet::new();
        if !only(
            object,
            &[
                "op",
                "collection",
                "groupField",
                "group",
                "valueField",
                "choices",
                "mode",
                "context",
            ],
        ) || projection["$"] != "rows"
            || !projected.iter().any(|field| field == "issuer")
            || fields["issuer"] != "string"
            || spec["groupField"] == spec["valueField"]
            || !["groupField", "valueField"].iter().all(|field| {
                spec[field].as_str().is_some_and(|name| {
                    name != "issuer" && projected.contains(&spec[field]) && fields[name] == "string"
                })
            })
            || !matches!(spec["mode"].as_str(), Some("present" | "available"))
            || !(spec["context"] == "view"
                || spec["context"] == "related" && related_collection(self.display)?.is_some())
            || !spec["choices"].as_array().is_some_and(|options| {
                (1..=16).contains(&options.len())
                    && options.iter().all(|option| {
                        option.as_str().is_some_and(|value| {
                            !value.is_empty() && value.len() <= 96 && names.insert(value)
                        })
                    })
            })
        {
            return Err(invalid());
        }
        self.value(&spec["group"], depth + 1, row, false)
    }

    fn related_text_projection(&self, value: &Value, root: bool) -> Result<bool> {
        let Some(relation) = related_collection(self.display)? else {
            return Ok(false);
        };
        let Some(collection) = value["collection"].as_str() else {
            return Ok(false);
        };
        let Some(field) = value["field"].as_str() else {
            return Ok(false);
        };
        let rows = &self.plan["view"][collection];
        let Some(table) = rows["table"].as_str() else {
            return Ok(false);
        };
        let Some(fields) = rows["project"].as_array() else {
            return Ok(false);
        };
        Ok(field != "issuer"
            && rows["$"] == "rows"
            && (!root || table == relation && fields.iter().any(|name| name == "$key"))
            && fields.iter().any(|name| name == field)
            && self.plan["tables"][table]["fields"][field] == "string")
    }

    fn item_scalar(&self, value: &Value, object: &Map<String, Value>) -> bool {
        let Some(fields) = self.item_fields() else {
            return false;
        };
        let Some(field) = value["field"].as_str() else {
            return false;
        };
        let Some(kind) = value["type"].as_str() else {
            return false;
        };
        if !only(object, &["op", "field", "type", "projection"]) {
            return false;
        }
        let Some(projection) = object.get("projection") else {
            return matches!(kind, "text" | "integer" | "boolean")
                && fields.contains(&value["field"]);
        };
        let archived = &self.display["publicItemArchive"];
        if projection.as_str().is_some()
            && projection == &archived["output"]
            && if kind == "present" {
                archived["fields"]
                    .as_array()
                    .is_some_and(|fields| fields.contains(&value["field"]))
            } else {
                matches!(kind, "text" | "integer" | "boolean" | "dateTime")
                    && archived["summary"]["fields"]
                        .as_array()
                        .is_some_and(|fields| fields.contains(&value["field"]))
            }
        {
            return true;
        }
        if self.display.get("publicItemProseReferences").is_some()
            && projection == "$item"
            && matches!(
                (field, kind),
                ("bodyParts" | "backlinks", "present")
                    | ("moreMentions" | "moreBacklinks", "boolean")
            )
        {
            return true;
        }
        if projection.as_str().is_some()
            && projection == &self.display["publicRecordLookup"]["activity"]
            && matches!(
                (field, kind),
                ("createdAt", "dateTime") | ("$projection", "present")
            )
        {
            return true;
        }
        if self.display["publicRecordLookup"]["ownership"] == "issuer"
            && projection == "$item"
            && matches!(
                (field, kind),
                ("authorship", "text") | ("canEdit", "boolean")
            )
        {
            return true;
        }
        self.trusted_item_context
            && matches!(
                (projection.as_str(), field, kind),
                (Some("$item"), "authorship", "text")
                    | (
                        Some("$item"),
                        "canEdit" | "moreMentions" | "moreBacklinks",
                        "boolean"
                    )
                    | (Some("$item"), "bodyParts" | "backlinks", "present")
                    | (Some("discussion"), "createdAt", "dateTime")
                    | (Some("discussion"), "$projection", "present")
                    | (Some("webLinks"), "canAdd" | "more", "boolean")
            )
    }

    fn checked_item_children(
        &mut self,
        spec: &'a Value,
    ) -> Result<BTreeMap<&'a str, &'static str>> {
        let archive = &self.display["publicItemArchive"];
        let object = spec.as_object().ok_or_else(invalid)?;
        let sources = spec["sources"].as_array().ok_or_else(invalid)?;
        let preview = spec["op"] == "itemPreview";
        if self.item_fields().is_none()
            || !only(object, &["op", "sources", "pageSize", "empty"])
            || !(1..=2).contains(&sources.len())
            || !spec["pageSize"]
                .as_u64()
                .is_some_and(|size| (1..=if preview { 256 } else { 100 }).contains(&size))
            || spec["empty"].as_str().is_none_or(|text| text.len() > 480)
        {
            return Err(invalid());
        }
        let identifier = |value: &'a Value| value.as_str().filter(|name| child_field_name(name));
        let mut used = BTreeSet::new();
        let mut aliases = BTreeMap::new();
        for source in sources {
            let shape = source.as_object().ok_or_else(invalid)?;
            let projection = if preview && source["projection"] == "$item" {
                "$item"
            } else {
                identifier(&source["projection"]).ok_or_else(invalid)?
            };
            let collection = identifier(&source["collection"]).ok_or_else(invalid)?;
            let key = identifier(&source["key"]).ok_or_else(invalid)?;
            let fields = source["fields"].as_object().ok_or_else(invalid)?;
            let paged = spec["op"] == "itemChildren";
            if self
                .item_source_modes
                .insert((projection, collection), paged)
                .is_some_and(|previous| previous != paged)
            {
                return Err(invalid());
            }
            let declared_discussion = &self.display["publicItemEditedWindow"];
            let edited = spec["op"] == "itemChildren"
                && key == "id"
                && declared_discussion["output"] == projection
                && declared_discussion["collection"] == collection;
            let discussion = spec["op"] == "itemChildren"
                && self.trusted_item_context
                && projection == "discussion"
                && collection == "comments"
                && key == "id";
            let retained_detail = preview
                && (self.trusted_item_context
                    || self.display.get("publicItemProseReferences").is_some())
                && projection == "$item"
                && key == "key"
                && matches!(collection, "bodyParts" | "backlinks");
            let retained_links = preview
                && self.trusted_item_context
                && projection == "webLinks"
                && collection == "links"
                && key == "id";
            let declared_window = &self.display["publicItemChildWindow"];
            let declared = preview
                && key == "id"
                && declared_window["output"] == projection
                && declared_window["collection"] == collection;
            if !only(
                shape,
                &["projection", "collection", "key", "fields", "permission"],
            ) || ((retained_links || declared) && source["permission"] != "canAdd")
                || (!retained_links && !declared && shape.contains_key("permission"))
                || !used.insert((projection, collection))
                || !(1..=8).contains(&fields.len())
                || !(discussion
                    || edited
                    || retained_detail
                    || retained_links
                    || declared
                    || archive["output"] == projection
                        && archive["fields"]
                            .as_array()
                            .is_some_and(|fields| fields.iter().any(|field| field == collection)))
            {
                return Err(invalid());
            }
            for (name, field) in fields {
                let Some([field, kind]) = field.as_array().map(Vec::as_slice) else {
                    return Err(invalid());
                };
                if !child_field_name(name)
                    || identifier(field).is_none()
                    || !if discussion || edited {
                        matches!(
                            (field.as_str(), kind.as_str()),
                            (Some("id" | "body"), Some("text"))
                                | (Some("createdAt" | "editedAt"), Some("dateTime"))
                                | (Some("issuer"), Some("self" | "manage"))
                        )
                    } else if retained_detail {
                        matches!(
                            (field.as_str(), kind.as_str()),
                            (Some("number"), Some("integer"))
                        ) || kind == "text"
                            && field
                                == if collection == "bodyParts" {
                                    "text"
                                } else {
                                    "title"
                                }
                    } else if declared {
                        let table = declared_window["relation"].as_str().ok_or_else(invalid)?;
                        let column = field.as_str().ok_or_else(invalid)?;
                        (column == "id" && kind == "text")
                            || declared_window["fields"]
                                .as_array()
                                .is_some_and(|fields| fields.contains(field))
                                && matches!(
                                    (
                                        self.plan["tables"][table]["fields"][column].as_str(),
                                        kind.as_str()
                                    ),
                                    (Some("string"), Some("text" | "httpUrl"))
                                        | (Some("integer"), Some("integer" | "dateTime"))
                                )
                            || column == "issuer"
                                && matches!(kind.as_str(), Some("self" | "manage"))
                                && declared_window["fields"]
                                    .as_array()
                                    .is_some_and(|fields| fields.contains(field))
                    } else if retained_links {
                        matches!(
                            (field.as_str(), kind.as_str()),
                            (Some("id" | "kind" | "label" | "url"), Some("text"))
                                | (Some("url"), Some("httpUrl"))
                                | (Some("addedAt"), Some("dateTime"))
                                | (Some("issuer"), Some("self" | "manage"))
                        )
                    } else {
                        matches!(
                            kind.as_str(),
                            Some("text" | "dateTime" | "integer" | "httpUrl")
                        )
                    }
                {
                    return Err(invalid());
                }
                let category = match kind.as_str() {
                    Some("self" | "manage") => "boolean",
                    Some("integer") => "integer",
                    Some("httpUrl") => "httpUrl",
                    _ => "text",
                };
                if aliases
                    .insert(name.as_str(), category)
                    .is_some_and(|prior| prior != category)
                {
                    return Err(invalid());
                }
            }
        }
        Ok(aliases)
    }

    fn projected(&self, field: &str, row: bool) -> bool {
        if row && let Some(fields) = &self.item_child_fields {
            return field == "$key" || fields.contains_key(field);
        }
        if self.search_hit && row {
            return base_search_field(field)
                || self
                    .search_fields
                    .is_some_and(|fields| fields.contains_key(field));
        }
        if self.record.is_some() {
            return matches!(field, "pending" | "ready" | "error");
        }
        safe_name(field)
            && self.presentation.map_or_else(
                || row || self.plan["view"].get(field).is_some(),
                |presentation| projected(field, presentation, row),
            )
    }

    fn action_argument(
        &mut self,
        value: &Value,
        shape: &Value,
        depth: usize,
        row: bool,
    ) -> Result<()> {
        let kind = shape["type"].as_str().ok_or_else(invalid)?;
        if !aggregate_argument(shape) {
            let row_key = kind == "string"
                && row
                && self.root_collection.is_some()
                && value.as_object().is_some_and(|binding| {
                    binding.len() == 1 && binding.get("slot").is_some_and(|slot| slot == "$key")
                });
            if !(row_key
                || primitive_field(value, &shape["type"])
                || (value.is_null() && shape["nullable"] == true))
            {
                return Err(invalid());
            }
            return self.value(value, depth, row, false);
        }
        if depth >= 24 || self.remaining == 0 || value.as_object().is_none_or(|o| o.len() != 1) {
            return Err(invalid());
        }
        self.remaining -= 1;
        if kind == "array" {
            let values = value["arrayArg"]
                .as_array()
                .filter(|values| values.len() <= 128)
                .ok_or_else(invalid)?;
            for entry in values {
                self.action_argument(entry, &shape["items"], depth + 1, row)?;
            }
            return Ok(());
        }
        let fields = value["recordArg"]
            .as_object()
            .filter(|fields| fields.len() <= 32)
            .ok_or_else(invalid)?;
        let (discriminator, layout) = if kind == "tagged" {
            let tag = shape["tag"].as_str().ok_or_else(invalid)?;
            let label = fields
                .get(tag)
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            (Some(tag), shape["variants"].get(label))
        } else {
            (None, shape.get("fields"))
        };
        let layout = layout.and_then(Value::as_object).ok_or_else(invalid)?;
        if layout
            .iter()
            .any(|(key, field)| field["required"] == true && !fields.contains_key(key))
        {
            return Err(invalid());
        }
        for (key, child) in fields {
            if matches!(key.as_str(), "__proto__" | "prototype" | "constructor") {
                return Err(invalid());
            }
            if discriminator != Some(key.as_str()) {
                let field = layout.get(key).ok_or_else(invalid)?;
                self.action_argument(child, &field["shape"], depth + 1, row)?;
            }
        }
        Ok(())
    }

    fn value(&mut self, value: &Value, depth: usize, row: bool, matching: bool) -> Result<()> {
        if self.remaining == 0 || depth == 24 {
            return Err(invalid());
        }
        self.remaining -= 1;
        if let Some(object) = value.as_object() {
            if object.len() == 1 {
                if value["editorActive"] == true {
                    return (row && self.projected("$key", row))
                        .then_some(())
                        .ok_or_else(invalid);
                }
                if let Some(name) = value["childInput"].as_str() {
                    return self
                        .child_inputs
                        .is_some_and(|inputs| inputs.contains_key(name))
                        .then_some(())
                        .ok_or_else(invalid);
                }
                if let Some(name) = value["recordField"].as_str() {
                    if self.record.is_some_and(|record| record.contains_key(name)) {
                        return Ok(());
                    }
                    return Err(invalid());
                }
                if let Some(name) = slot(value) {
                    if self.projected(name, row) {
                        return Ok(());
                    }
                } else if let Some(name) = value["root"].as_str() {
                    if row && self.projected(name, false) {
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
                    "stringSlice" => value["args"]
                        .as_array()
                        .map(Vec::len)
                        .filter(|len| (1..=3).contains(len))
                        .ok_or_else(invalid)?,
                    "not" => 1,
                    "and" | "eq" | "add" | "coalesce" | "get" => 2,
                    "if" => 3,
                    "viewerIs" if self.record.is_none() && only(object, &["op", "value"]) => {
                        return self.value(&value["value"], depth + 1, row, matching);
                    }
                    "viewerCanWrite" if self.record.is_none() && only(object, &["op"]) => {
                        return Ok(());
                    }
                    "textExcerpt"
                        if only(object, &["op", "value", "limit"])
                            && value["limit"]
                                .as_u64()
                                .is_some_and(|n| (1..=256).contains(&n)) =>
                    {
                        return self.value(&value["value"], depth + 1, row, matching);
                    }
                    "principalBadge"
                        if row
                            && !matching
                            && only(object, &["op", "value"])
                            && slot(&value["value"]) == Some("issuer") =>
                    {
                        return self.value(&value["value"], depth + 1, true, false);
                    }
                    "firstProjectedBoolean"
                        if !matching && only(object, &["op", "rows", "field"]) =>
                    {
                        let rows = &value["rows"];
                        let collection = slot(rows)
                            .or_else(|| rows["root"].as_str())
                            .ok_or_else(invalid)?;
                        let projection = &self.plan["view"][collection];
                        let field = value["field"].as_str().ok_or_else(invalid)?;
                        let table = projection["table"].as_str().ok_or_else(invalid)?;
                        if projection["$"] != "rows"
                            || self.plan["tables"][table]["fields"][field] != "boolean"
                            || !projection["project"]
                                .as_array()
                                .is_some_and(|fields| fields.iter().any(|name| name == field))
                        {
                            return Err(invalid());
                        }
                        return self.value(rows, depth + 1, row, false);
                    }
                    "hasProjectedKey" | "projectedKeyCount"
                        if only(object, &["op", "rows", "field", "key"])
                            && value["field"].as_str().is_some_and(safe_name)
                            && (slot(&value["rows"]).is_some()
                                || value["rows"]["root"].is_string()) =>
                    {
                        self.value(&value["rows"], depth + 1, row, false)?;
                        return self.value(&value["key"], depth + 1, row, matching);
                    }
                    "sumRows" if !row && !matching && only(object, &["op", "array", "fields"]) => {
                        let fields = value["fields"].as_array().ok_or_else(invalid)?;
                        let mut distinct = std::collections::BTreeSet::new();
                        if slot(&value["array"]).is_none()
                            || !(1..=8).contains(&fields.len())
                            || fields.iter().any(|field| {
                                !field
                                    .as_str()
                                    .is_some_and(|name| safe_name(name) && distinct.insert(name))
                            })
                        {
                            return Err(invalid());
                        }
                        return self.value(&value["array"], depth + 1, row, false);
                    }
                    "scopeLabel"
                        if only(object, &["op", "base", "unnamedRoom"])
                            && ["base", "unnamedRoom"].into_iter().all(|field| {
                                value[field]
                                    .as_str()
                                    .is_some_and(|text| !text.is_empty() && text.len() <= 320)
                            }) =>
                    {
                        return Ok(());
                    }
                    "relatedRootKey"
                        if only(object, &["op"]) && related_collection(self.display)?.is_some() =>
                    {
                        return Ok(());
                    }
                    "relatedRootText"
                        if only(object, &["op", "collection", "field"])
                            && self.related_text_projection(value, true)? =>
                    {
                        return Ok(());
                    }
                    "relatedHasKey"
                        if only(object, &["op", "collection", "field", "key"])
                            && self.related_text_projection(value, false)? =>
                    {
                        return self.value(&value["key"], depth + 1, row, false);
                    }
                    "attachmentDirectoryAvailable" if only(object, &["op"]) => {
                        return Ok(());
                    }
                    "relatedIsSelected"
                        if only(object, &["op", "key"])
                            && related_collection(self.display)?.is_some() =>
                    {
                        return self.value(&value["key"], depth + 1, row, false);
                    }
                    "itemState"
                        if self.item_fields().is_some()
                            && only(object, &["op", "field"])
                            && matches!(
                                value["field"].as_str(),
                                Some("active" | "loading" | "ready" | "error" | "key")
                            ) =>
                    {
                        return Ok(());
                    }
                    "itemValue" if self.item_scalar(value, object) => {
                        return Ok(());
                    }
                    "referenceState"
                        if self.reference_window()
                            && only(object, &["op", "mode"])
                            && matches!(value["mode"].as_str(), Some("linked" | "choices")) =>
                    {
                        return Ok(());
                    }
                    "windowState"
                        if self.display.get("publicSearchLookup").is_some()
                            && only(object, &["op", "field"])
                            && matches!(
                                value["field"].as_str(),
                                Some("hasRows" | "more" | "fewer")
                            ) =>
                    {
                        return Ok(());
                    }
                    "searchState"
                        if self.display.get("publicSearchLookup").is_some()
                            && only(object, &["op", "field"])
                            && matches!(
                                value["field"].as_str(),
                                Some("query" | "active" | "ready" | "hasMatches")
                            ) =>
                    {
                        return Ok(());
                    }
                    "calendarField"
                        if only(object, &["op", "field"])
                            && matches!(value["field"].as_str(), Some("date" | "timezone")) =>
                    {
                        return Ok(());
                    }
                    "civilDate"
                        if only(object, &["op", "value", "style"])
                            && matches!(value["style"].as_str(), Some("full" | "medium")) =>
                    {
                        return self.value(&value["value"], depth + 1, row, matching);
                    }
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

    fn list(&mut self, value: &'a Value, depth: usize, rows: usize) -> Result<()> {
        for node in value.as_array().ok_or_else(invalid)? {
            self.node(node, depth, rows)?;
        }
        Ok(())
    }

    fn child_input_types(
        &mut self,
        node: &'a Value,
        child: &'a Value,
        depth: usize,
        nested: bool,
    ) -> Result<Option<&'a Map<String, Value>>> {
        let (declared, values) = match (child.get("inputTypes"), node.get("inputs")) {
            (None, None) => return Ok(None),
            (Some(declared), Some(values)) => (
                declared.as_object().ok_or_else(invalid)?,
                values.as_object().ok_or_else(invalid)?,
            ),
            _ => return Err(invalid()),
        };
        if !(1..=8).contains(&declared.len()) || !declared.keys().eq(values.keys()) {
            return Err(invalid());
        }
        for (name, kind) in declared {
            let value = &values[name];
            if !safe_name(name) || !matches!(kind.as_str(), Some("string" | "integer" | "boolean"))
            {
                return Err(invalid());
            }
            let one_field = value.as_object().is_some_and(|binding| binding.len() == 1);
            if let Some(field) = value["parent"].as_str().filter(|_| one_field) {
                let parent = self
                    .root_collection
                    .filter(|_| nested)
                    .ok_or_else(invalid)?;
                if !safe_name(field)
                    || !self.plan["view"][parent]["project"]
                        .as_array()
                        .is_some_and(|fields| fields.iter().any(|column| column == field))
                    || self.remaining == 0
                    || depth == 24
                {
                    return Err(invalid());
                }
                self.remaining -= 1;
            } else {
                if !(primitive_field(value, kind)
                    || one_field && (slot(value).is_some() || value["root"].is_string()))
                {
                    return Err(invalid());
                }
                self.value(value, depth, true, false)?;
            }
        }
        Ok(Some(declared))
    }

    fn node(&mut self, node: &'a Value, depth: usize, row_depth: usize) -> Result<()> {
        if self.remaining == 0 || depth == 24 {
            return Err(invalid());
        }
        self.remaining -= 1;
        let row = row_depth > 0;
        let Some(object) = node.as_object() else {
            return self.value(node, depth, row, false);
        };
        if self.record.is_some()
            && [
                "action",
                "field",
                "effectText",
                "effectDialog",
                "effectRecord",
                "rows",
                "child",
            ]
            .iter()
            .any(|member| object.contains_key(*member))
        {
            return Err(invalid());
        }
        if let Some(effect) = object.get("effectDialog") {
            let verb = effect
                .as_str()
                .filter(|verb| safe_name(verb))
                .ok_or_else(invalid)?;
            let prompt = node["prompt"]
                .as_str()
                .filter(|name| safe_name(name))
                .ok_or_else(invalid)?;
            let scheduled = self.plan["events"][verb].as_array().is_some_and(|steps| {
                steps.iter().any(|step| {
                    step["op"] == "schedule"
                        && step["sink"] == "loopback"
                        && step["payload"]["$"] == "arg"
                        && step["payload"]["name"] == prompt
                })
            });
            if !only(object, &["effectDialog", "prompt", "clear", "stop"])
                || object
                    .get("stop")
                    .is_some_and(|flag| *flag != true || !object.contains_key("clear"))
                || row
                || self.presentation.is_some()
                || self.display["verbs"][verb]["args"][prompt]["type"] != "string"
                || !scheduled
                || !self.stream_bindings.insert(verb)
            {
                return Err(invalid());
            }
            if let Some(clear) = object.get("clear") {
                let clear = clear
                    .as_str()
                    .filter(|name| safe_name(name))
                    .ok_or_else(invalid)?;
                if !self.plan["events"][clear]
                    .as_array()
                    .is_some_and(Vec::is_empty)
                    || !self.display["verbs"][clear]["args"]
                        .as_object()
                        .is_some_and(Map::is_empty)
                    || !self.plan["events"][verb].as_array().is_some_and(|steps| {
                        steps
                            .iter()
                            .all(|step| matches!(step["op"].as_str(), Some("schedule" | "require")))
                    })
                    || !self.stream_bindings.insert(clear)
                {
                    return Err(invalid());
                }
            }
            return Ok(());
        }
        if let Some(effect) = object.get("effectRecord") {
            let verb = effect
                .as_str()
                .filter(|verb| safe_name(verb))
                .ok_or_else(invalid)?;
            let record = self.plan["events"][verb]
                .as_array()
                .and_then(|steps| {
                    steps.iter().find(|step| {
                        step["op"] == "schedule" && step["sink"] == "loopback-typed-record"
                    })
                })
                .and_then(|step| commonfabric_core_engine::response_fields(&step["response"]))
                .ok_or_else(invalid)?;
            if !only(object, &["effectRecord", "children"])
                || row
                || self.presentation.is_some()
                || !self.stream_bindings.insert(verb)
            {
                return Err(invalid());
            }
            self.record = Some(record);
            let result = self.list(&node["children"], depth + 1, 0);
            self.record = None;
            return result;
        }
        if let Some(effect) = object.get("effectText") {
            let verb = effect
                .as_str()
                .filter(|verb| safe_name(verb))
                .ok_or_else(invalid)?;
            let scheduled = self.plan["events"][verb].as_array().is_some_and(|steps| {
                steps
                    .iter()
                    .any(|step| step["op"] == "schedule" && step["sink"] == "loopback")
            });
            if object.len() != 1
                || row
                || self.presentation.is_some()
                || !scheduled
                || !self.stream_bindings.insert(verb)
            {
                return Err(invalid());
            }
            return Ok(());
        }
        if let Some(rows) = object.get("rows") {
            if self.item_child_fields.is_some() {
                return Err(invalid());
            }
            if rows["op"] == "scopedRows" {
                let shape = rows.as_object().ok_or_else(invalid)?;
                let collection = slot(&rows["rows"]).ok_or_else(invalid)?;
                let projection = &self.plan["view"][collection];
                if row
                    || self.search_hit
                    || self.record.is_some()
                    || !only(object, &["rows", "key", "item"])
                    || node["key"] != "$key"
                    || !only(shape, &["op", "rows", "context", "test"])
                    || !(rows["context"] == "view"
                        || rows["context"] == "related"
                            && related_collection(self.display)?.is_some())
                    || projection["$"] != "rows"
                    || !projection["project"]
                        .as_array()
                        .is_some_and(|fields| fields.iter().any(|field| field == "$key"))
                {
                    return Err(invalid());
                }
                self.value(&rows["test"], depth + 1, true, true)?;
                let prior = self.root_collection.replace(collection);
                let result = self.node(&node["item"], depth + 1, 1);
                self.root_collection = prior;
                return result;
            }
            if rows["op"] == "groupedChoices" {
                if self.search_hit
                    || self.record.is_some()
                    || row_depth > 2
                    || !only(object, &["rows", "key", "item"])
                    || node["key"] != "$key"
                {
                    return Err(invalid());
                }
                self.grouped_choices(rows, depth, row)?;
                self.item_child_fields = Some(BTreeMap::from([
                    ("group", "text"),
                    ("value", "text"),
                    ("count", "integer"),
                    ("mine", "boolean"),
                ]));
                let result = self.node(&node["item"], depth + 1, row_depth + 1);
                self.item_child_fields = None;
                return result;
            }
            if matches!(
                rows["op"].as_str(),
                Some("itemChildren" | "itemPreview" | "itemLocal")
            ) {
                let paged = rows["op"] == "itemChildren";
                if (paged && self.item_children_seen)
                    || self.search_hit
                    || self.record.is_some()
                    || row_depth > 1
                    || (row && self.presentation != Some("topics"))
                    || !only(object, &["rows", "key", "item"])
                    || node["key"] != "$key"
                {
                    return Err(invalid());
                }
                self.item_children_seen |= paged;
                self.item_child_fields = Some(self.checked_item_children(rows)?);
                let result = self.node(&node["item"], depth + 1, row_depth + 1);
                self.item_child_fields = None;
                return result;
            }
            let references = rows["referenceRows"].as_str().is_some();
            if references
                || rows == &serde_json::json!({"searchHits":true})
                || rows == &serde_json::json!({"windowRows":true})
            {
                if row
                    || self.record.is_some()
                    || self.display.get("publicSearchLookup").is_none()
                    || references
                        && (!self.reference_window()
                            || rows
                                .as_object()
                                .is_none_or(|rows| !only(rows, &["referenceRows"]))
                            || !matches!(
                                rows["referenceRows"].as_str(),
                                Some("linked" | "choices")
                            )
                            || object.contains_key("searchFields"))
                    || !only(object, &["rows", "key", "item", "searchFields"])
                    || node["key"] != "$key"
                {
                    return Err(invalid());
                }
                if let Some(fields) = object.get("searchFields") {
                    let fields = fields.as_object().ok_or_else(invalid)?;
                    if fields.len() > 8
                        || fields.iter().any(|(name, binding)| {
                            !safe_name(name)
                                || name.len() > 64
                                || !name.as_bytes()[0].is_ascii_alphabetic()
                                || !name
                                    .bytes()
                                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                                || base_search_field(name)
                                || !supported_search_field(self.display, binding)
                        })
                    {
                        return Err(invalid());
                    }
                    self.search_fields = Some(fields);
                }
                self.search_hit = true;
                let result = self.node(&node["item"], depth + 1, 1);
                self.search_hit = false;
                self.search_fields = None;
                return result;
            }
            if self.search_hit {
                return Err(invalid());
            }
            let nested = node.get("parentField").is_some() || node.get("placementField").is_some();
            let collection = if nested {
                rows["root"].as_str()
            } else {
                slot(rows)
            }
            .ok_or_else(invalid)?;
            let parent = if nested {
                if row_depth != 1
                    || self.presentation.is_some()
                    || !only(
                        object,
                        &["rows", "parentField", "placementField", "key", "item"],
                    )
                    || node["item"].get("child").is_none()
                {
                    return Err(invalid());
                }
                let root = self.root_collection.ok_or_else(invalid)?;
                Some(parent_binding(self.plan, root, collection, node)?)
            } else {
                if row_depth >= if self.presentation.is_some() { 3 } else { 1 }
                    || !only(object, &["rows", "order", "textKey", "key", "item"])
                {
                    return Err(invalid());
                }
                None
            };
            if node["key"] != "$key" {
                return Err(invalid());
            }
            self.value(rows, depth, row, false)?;
            if let Some(text) = object.get("textKey") {
                let field = text
                    .as_str()
                    .filter(|value| *value != "$key" && safe_name(value))
                    .ok_or_else(invalid)?;
                if row
                    || self.presentation.is_some()
                    || object.contains_key("order")
                    || node["item"]
                        != serde_json::json!({"tag":"li","attrs":{},"children":[{"slot":field}]})
                {
                    return Err(invalid());
                }
                return self.node(&node["item"], depth + 1, row_depth + 1);
            }

            if let Some(order) = object.get("order") {
                let source = slot(rows).ok_or_else(invalid)?;
                let ordering = slot(order).ok_or_else(invalid)?;
                if row
                    || !keyed_projection(&self.plan["view"][source])
                    || !keyed_projection(&self.plan["view"][ordering])
                {
                    return Err(invalid());
                }
                self.value(order, depth, false, false)?;
            }
            if let Some(child) = node["item"].get("child") {
                if row && !nested
                    || self.presentation.is_some()
                    || !node["item"]
                        .as_object()
                        .is_some_and(|item| only(item, &["child", "inputs", "item"]))
                {
                    return Err(invalid());
                }
                let verbs = child_verbs(child)?;
                if self
                    .children
                    .values()
                    .any(|existing| child["site"] == existing.site)
                {
                    return Err(invalid());
                }
                for verb in &verbs {
                    let binding = child_binding(
                        self.plan,
                        self.display,
                        collection,
                        child,
                        verb,
                        &verbs,
                        parent.clone(),
                    )?;
                    if self.children.insert((*verb).into(), binding).is_some() {
                        return Err(invalid());
                    }
                }
                let content = node["item"].get("item").ok_or_else(invalid)?;
                let inputs = self.child_input_types(&node["item"], child, depth + 1, nested)?;
                let previous = std::mem::replace(&mut self.child_inputs, inputs);
                let result = self.node(content, depth + 1, row_depth + 1);
                self.child_inputs = previous;
                return result;
            }
            let prior = self.root_collection;
            if !row {
                self.root_collection = Some(collection);
            }
            let result = self.node(&node["item"], depth + 1, row_depth + 1);
            self.root_collection = prior;
            return result;
        }
        if let Some(test) = object.get("test") {
            if !only(object, &["test", "yes", "no"]) {
                return Err(invalid());
            }
            self.value(test, depth, row, false)?;
            self.list(&node["yes"], depth + 1, row_depth)?;
            return self.list(&node["no"], depth + 1, row_depth);
        }
        let Some(tag) = node["tag"].as_str() else {
            return self.value(node, depth, row, false);
        };
        if !TAGS.contains(&tag)
            || !only(
                object,
                &["tag", "attrs", "children", "action", "field", "input"],
            )
        {
            return Err(invalid());
        }
        let attrs = node["attrs"].as_object().ok_or_else(invalid)?;
        if attrs.len() > 24 {
            return Err(invalid());
        }
        if let Some(marker) = attrs.get("data-mount-on-open")
            && (tag != "details" || marker != "" || node["children"][0]["tag"] != "summary")
        {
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
            if name == "data-browser-activation"
                || name == "max"
                    && (tag != "input" || attrs.get("type").and_then(Value::as_str) != Some("date"))
                || !(ATTRS.contains(&name.as_str())
                    || custom
                    || tag == "cf-checkbox" && name == "checked")
            {
                return Err(invalid());
            }
            self.value(value, depth, row, false)?;
        }
        for (marker, element) in [("data-shell-tab", "a"), ("data-shell-panel", "section")] {
            if let Some(tab) = attrs.get(marker)
                && (tag != element
                    || !tab.as_str().is_some_and(|token| {
                        token.len() <= 32
                            && token.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                            && token
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    })
                    || attrs.contains_key("href")
                    || attrs.contains_key("target")
                    || object.contains_key("action"))
            {
                return Err(invalid());
            }
        }
        if let Some(input) = node.get("input") {
            let input = input.as_object().ok_or_else(invalid)?;
            let verb = input
                .get("verb")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let arg = input
                .get("arg")
                .and_then(Value::as_str)
                .ok_or_else(invalid)?;
            let args = self.display["verbs"][verb]["args"]
                .as_object()
                .ok_or_else(invalid)?;
            let event = self.plan["events"][verb].as_array().ok_or_else(invalid)?;
            let [write] = event.as_slice() else {
                return Err(invalid());
            };
            let table = write["table"].as_str().ok_or_else(invalid)?;
            let schema = &self.plan["tables"][table];
            if !only(input, &["verb", "arg"])
                || tag != "textarea"
                || row
                || object.contains_key("action")
                || !attrs.contains_key("value")
                || attrs.contains_key("data-draft-key")
                || args.len() != 1
                || !args
                    .get(arg)
                    .is_some_and(|arg| arg["required"] == true && arg["type"] == "string")
                || write["op"] != "put"
                || write["key"] != serde_json::json!({"$":"actor"})
                || schema["read"] != "self"
                || schema["write"] != "self"
                || !write["fields"].as_object().is_some_and(|fields| {
                    fields.iter().any(|(field, value)| {
                        schema["fields"][field] == "string"
                            && *value == serde_json::json!({"$":"arg","name":arg})
                    })
                })
            {
                return Err(invalid());
            }
        }
        let editor_toggle = attrs.get("data-editor-toggle");
        let editor_save = attrs.get("data-editor-save");
        if let Some(key) = editor_toggle.or(editor_save)
            && (!row
                || slot(key) != Some("$key")
                || if editor_toggle.is_some() {
                    editor_save.is_some()
                        || tag != "button"
                        || attrs.get("type").and_then(Value::as_str) != Some("button")
                        || object.contains_key("action")
                } else {
                    tag != "form"
                        || node["action"].get("local").is_some()
                        || !node["action"]["args"].as_object().is_some_and(|args| {
                            args.values().any(|argument| slot(argument) == Some("$key"))
                        })
                })
        {
            return Err(invalid());
        }
        let external = tag == "a"
            && attrs.get("href").and_then(slot).is_some_and(|field| {
                self.item_child_fields.as_ref().map_or_else(
                    || self.presentation == Some("topics") && field == "safeUrl",
                    |fields| fields.get(field) == Some(&"httpUrl"),
                )
            })
            && node["attrs"]["data-external-link"] == ""
            && node["attrs"]["target"] == "_blank"
            && node["attrs"]["rel"] == "noopener noreferrer";
        if !external
            && (attrs.get("href").is_some_and(|href| !local_link(href))
                || ["data-external-link", "target", "rel"]
                    .iter()
                    .any(|attribute| attrs.contains_key(*attribute)))
        {
            return Err(invalid());
        }
        if tag == "cf-checkbox"
            && (!attrs.contains_key("checked")
                || !node["action"].is_object()
                || node["action"].get("local").is_some())
        {
            return Err(invalid());
        }
        if tag == "cf-button"
            && (node["attrs"]["type"] != "button"
                || !node["action"].is_object()
                || node["action"].get("local").is_some())
        {
            return Err(invalid());
        }
        if tag == "input"
            && matches!(node["attrs"]["type"].as_str(), Some("date" | "number"))
            && !node["field"].as_str().is_some_and(|field| {
                self.text_form.is_some_and(|verb| {
                    self.display["verbs"][verb]["args"][field]["type"] == "integer"
                })
            })
        {
            return Err(invalid());
        }
        if tag == "cf-input"
            && (!node["field"].as_str().is_some_and(|field| {
                self.text_form.is_some_and(|verb| {
                    self.display["verbs"][verb]["args"][field]["type"] == "string"
                })
            }) || !node["children"].as_array().is_some_and(Vec::is_empty)
                || attrs.iter().any(|(name, value)| {
                    !(matches!(
                        name.as_str(),
                        "name"
                            | "type"
                            | "required"
                            | "disabled"
                            | "class"
                            | "id"
                            | "value"
                            | "data-draft-key"
                    ) || name.starts_with("aria-"))
                        || match name.as_str() {
                            "type" => value != "text",
                            "value" => {
                                !value.is_string()
                                    && slot(value).is_none()
                                    && (value["op"] != "itemValue" || value["type"] != "text")
                            }
                            "data-draft-key" => false,
                            _ => !value.is_boolean() && !value.is_string(),
                        }
                }))
        {
            return Err(invalid());
        }
        if let Some(field) = object.get("field")
            && (!matches!(tag, "input" | "textarea" | "cf-input")
                || field != &node["attrs"]["name"]
                || !field.as_str().is_some_and(safe_name))
        {
            return Err(invalid());
        }
        if self.search_hit
            && (object.contains_key("action")
                || attrs.contains_key("data-editor-toggle")
                || attrs.contains_key("data-editor-save")
                || attrs.contains_key("data-activity-page")
                || attrs.contains_key("data-public-search")
                || attrs.get("data-item-key").is_some_and(|key| {
                    !matches!(
                        self.display["publicItemRoute"].as_str(),
                        Some("key" | "number")
                    ) || tag != "a"
                        || attrs.get("href").and_then(Value::as_str) != Some("#")
                        || slot(key) != Some("itemKey")
                }))
        {
            return Err(invalid());
        }
        let activity_page = attrs.get("data-activity-page");
        if let Some(page) = activity_page
            && (self.display.get("publicActivityWindow").is_none()
                || tag != "button"
                || !matches!(
                    (page.as_str(), node["action"]["verb"].as_str()),
                    (Some("more"), Some("activityPageMore"))
                        | (Some("fewer"), Some("activityPageFewer"))
                ))
        {
            return Err(invalid());
        }
        let search_control = attrs.get("data-public-search");
        if let Some(control) = search_control
            && (self.display.get("publicSearchLookup").is_none()
                || !match (control.as_str(), tag) {
                    (Some("form"), "form") => node["action"]["verb"] == "searchPublicRows",
                    (Some("clear"), "button") => node["action"]["verb"] == "clearPublicSearch",
                    (Some("results"), "div") | (Some("status"), "div" | "p") => {
                        !object.contains_key("action")
                            && node["children"].as_array().is_some_and(Vec::is_empty)
                    }
                    _ => false,
                })
        {
            return Err(invalid());
        }
        if let Some(board) = attrs.get("data-item-board")
            && (board != ""
                || self.item_fields().is_none()
                || tag != "a"
                || attrs.get("href").and_then(Value::as_str) != Some("#")
                || attrs.contains_key("data-item-key"))
        {
            return Err(invalid());
        }
        if let Some(clear) = attrs.get("data-clear-public-search")
            && (clear != ""
                || self.display.get("publicSearchLookup").is_none()
                || tag != "form"
                || attrs
                    .get("data-retain-input")
                    .is_some_and(|value| value == "")
                || node["action"].get("local").is_some()
                || node["action"]["verb"].as_str().is_none())
        {
            return Err(invalid());
        }
        if let Some(action) = object.get("action") {
            let spec = action.as_object().ok_or_else(invalid)?;
            let verb = action["verb"]
                .as_str()
                .filter(|verb| safe_name(verb))
                .ok_or_else(invalid)?;
            if !matches!(tag, "button" | "cf-button" | "cf-checkbox" | "form")
                || (tag == "button" && node["attrs"]["type"] != "button")
                || !only(spec, &["verb", "args", "local", "activation"])
                || spec.get("activation").is_some_and(|activation| {
                    activation != "browser" || tag != "button" || spec.contains_key("local")
                })
            {
                return Err(invalid());
            }
            let args = action["args"].as_object().ok_or_else(invalid)?;
            if args.len() > 32 {
                return Err(invalid());
            }
            if spec.contains_key("local") {
                let public_search = matches!(
                    (search_control.and_then(Value::as_str), verb),
                    (Some("form"), "searchPublicRows") | (Some("clear"), "clearPublicSearch")
                ) && args.is_empty();
                let activity_page = activity_page.is_some() && args.is_empty();
                if action["local"] != true
                    || !(public_search
                        || activity_page
                        || local_action(self.presentation, tag, verb, args))
                {
                    return Err(invalid());
                }
            } else {
                if search_control.is_some()
                    || activity_page.is_some()
                    || self.plan["events"].get(verb).is_none()
                {
                    return Err(invalid());
                }
                let signature = self.display["verbs"][verb]["args"]
                    .as_object()
                    .ok_or_else(invalid)?;
                if args
                    .keys()
                    .any(|name| !safe_name(name) || !signature.contains_key(name))
                {
                    return Err(invalid());
                }
            }
            let plan = self.plan;
            let button = !spec.contains_key("local") && matches!(tag, "button" | "cf-button");
            let inputs = &plan["eventInputs"][verb];
            if button
                && inputs.as_object().is_some_and(|fields| {
                    fields.iter().any(|(name, field)| {
                        field["required"] == true
                            && aggregate_argument(&field["shape"])
                            && !args.contains_key(name)
                    })
                })
            {
                return Err(invalid());
            }
            for (name, value) in args {
                let shape = &inputs[name]["shape"];
                if button && aggregate_argument(shape) {
                    self.action_argument(value, shape, depth, row)?;
                } else {
                    self.value(value, depth, row, false)?;
                }
            }
        }
        let previous_form = self.text_form;
        if tag == "form" {
            self.text_form = if node["action"]["local"] == true {
                None
            } else {
                node["action"]["verb"].as_str()
            };
        }
        let result = self.list(&node["children"], depth + 1, row_depth);
        self.text_form = previous_form;
        result
    }
}

/// Translate retained FabriChat display slots to the checked template bindings.
pub(crate) fn bridge_retained_chat_projection(template: &mut Value) {
    fn bridge(node: &mut Value, in_editor: bool, selected: bool) {
        let own = || json!({"op":"viewerIs","value":{"slot":"issuer"}});
        let replacement = match slot(node) {
            Some("editing") => json!({"editorActive":true}),
            Some("ownMessage") => own(),
            Some("author") => json!({"op":"if","args":[own(),"You",{"slot":"memberLabel"}]}),
            Some("shortAuthor") => json!({"op":"if","args":[own(),"Y",{"slot":"memberInitials"}]}),
            Some("threadPreview") => {
                json!({"op":"add","args":["Replying to: ",{"op":"textExcerpt","value":{"slot":"text"},"limit":180}]})
            }
            Some("canEdit") => json!({"op":"and","args":[{"op":"viewerCanWrite"}, own()]}),
            Some("edited") => {
                let source = if selected {
                    "selectedMessageEdits"
                } else {
                    "messageEdits"
                };
                json!({"op":"hasProjectedKey","rows":{"root":source},"field":"messageId","key":{"slot":"$key"}})
            }
            _ => Value::Null,
        };
        if !replacement.is_null() {
            *node = replacement;
            return;
        }
        if let Some(nodes) = node.as_array_mut() {
            for node in nodes {
                bridge(node, in_editor, selected);
            }
        } else if let Some(fields) = node.as_object_mut() {
            let toggle = fields.get("action").is_some_and(|action| {
                action["verb"] == "toggleMessageEditor"
                    && action["local"] == true
                    && slot(&action["args"]["row"]) == Some("$key")
            });
            let save = in_editor
                && fields.get("action").is_some_and(|action| {
                    action["verb"] == "editMessage"
                        && slot(&action["args"]["messageId"]) == Some("$key")
                });
            if toggle {
                fields.remove("action");
                if let Some(attrs) = fields.get_mut("attrs").and_then(Value::as_object_mut) {
                    attrs.insert("data-editor-toggle".into(), json!({"slot":"$key"}));
                }
            } else if save
                && let Some(attrs) = fields.get_mut("attrs").and_then(Value::as_object_mut)
            {
                attrs.insert("data-editor-save".into(), json!({"slot":"$key"}));
            }
            let editing = fields.get("test").and_then(slot) == Some("editing");
            let replies = fields.get("rows").and_then(slot) == Some("replies");
            for (key, value) in fields.iter_mut() {
                bridge(
                    value,
                    in_editor || editing && key == "yes",
                    selected || replies && key == "item",
                );
            }
        }
    }
    if template[0]["presentation"] == "fabrichat" {
        bridge(template, false, false);
    }
}

/// The first authored screen may bind its local selection to one collection.
pub(crate) fn related_collection(display: &Value) -> Result<Option<&str>> {
    let first = &display["template"][0];
    let screen = if first.get("presentation").is_some() {
        &first["children"][0]
    } else {
        first
    };
    screen["attrs"]
        .get("data-related-collection")
        .map(|value| {
            value
                .as_str()
                .filter(|relation| screen["tag"] == "section" && !relation.is_empty())
                .ok_or_else(invalid)
        })
        .transpose()
}

pub(crate) fn item_children_spec(node: &Value) -> Option<&Value> {
    match node {
        Value::Array(nodes) => nodes.iter().find_map(item_children_spec),
        Value::Object(node) => {
            let rows = node.get("rows").filter(|rows| rows["op"] == "itemChildren");
            rows.or_else(|| node.values().find_map(item_children_spec))
        }
        _ => None,
    }
}

pub(crate) fn uses_element_binding(node: &Value, attribute: &str) -> bool {
    match node {
        Value::Array(nodes) => nodes
            .iter()
            .any(|node| uses_element_binding(node, attribute)),
        Value::Object(node) => {
            node.get("attrs")
                .is_some_and(|attrs| attrs.get(attribute).is_some())
                || node
                    .values()
                    .any(|child| uses_element_binding(child, attribute))
        }
        _ => false,
    }
}

pub(crate) fn uses_item_projection(node: &Value, projection: &str, field: &str) -> bool {
    match node {
        Value::Array(nodes) => nodes
            .iter()
            .any(|node| uses_item_projection(node, projection, field)),
        Value::Object(node) => {
            (node.get("op").and_then(Value::as_str) == Some("itemValue")
                && node.get("projection").and_then(Value::as_str) == Some(projection)
                && node.get("field").and_then(Value::as_str) == Some(field))
                || node
                    .values()
                    .any(|node| uses_item_projection(node, projection, field))
        }
        _ => false,
    }
}

pub(crate) fn uses_operation(node: &Value, names: &[&str]) -> bool {
    match node {
        Value::Array(nodes) => nodes.iter().any(|node| uses_operation(node, names)),
        Value::Object(object) => {
            object
                .get("op")
                .and_then(Value::as_str)
                .is_some_and(|op| names.contains(&op))
                || object.values().any(|node| uses_operation(node, names))
        }
        _ => false,
    }
}

pub(crate) fn check_display(
    display: &Value,
    plan: &Value,
    trusted: Option<&str>,
) -> Result<BTreeMap<String, ChildBinding>> {
    if let Some(modules) = display.get("sourceModules") {
        let modules = modules.as_object().ok_or_else(invalid)?;
        if modules.len() > 32
            || modules.iter().any(|(name, source)| {
                name.strip_suffix(".child.tsx")
                    .or_else(|| name.strip_suffix(".ts"))
                    .is_none_or(|stem| {
                        stem.is_empty()
                            || !stem.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                            })
                    })
                    || source.as_str().is_none_or(|source| source.len() > 262_144)
            })
            || modules
                .values()
                .filter_map(Value::as_str)
                .map(str::len)
                .sum::<usize>()
                > 1_048_576
        {
            return Err(invalid());
        }
    }
    let Some(template) = display.get("template") else {
        return Ok(BTreeMap::new());
    };
    let (template, presentation) = match template.as_array().map(Vec::as_slice) {
        Some([wrapper]) if wrapper.get("presentation").is_some() => {
            let name = wrapper["presentation"].as_str().ok_or_else(invalid)?;
            let fields = wrapper.as_object().ok_or_else(invalid)?;
            if trusted != Some(name)
                || !matches!(name, "fabrichat" | "topics")
                || !only(fields, &["presentation", "children"])
            {
                return Err(invalid());
            }
            (&wrapper["children"], Some(name))
        }
        _ => (template, None),
    };
    let mut validator = Validator {
        remaining: 1024,
        stream_bindings: BTreeSet::new(),
        plan,
        display,
        presentation,
        trusted_item_context: trusted == Some("topics"),
        text_form: None,
        record: None,
        children: BTreeMap::new(),
        root_collection: None,
        search_hit: false,
        item_child_fields: None,
        item_children_seen: false,
        item_source_modes: BTreeMap::new(),
        search_fields: None,
        child_inputs: None,
    };
    validator.list(template, 0, 0)?;
    check_child_placement(template, &validator.children, None)?;
    let mut state_relations = std::collections::BTreeSet::new();
    for binding in child_occurrences(&validator.children) {
        if let Some(state) = &binding.state
            && (!state_relations.insert(&state.relation)
                || validator
                    .children
                    .values()
                    .any(|other| other.table == state.relation))
        {
            return Err(invalid());
        }
    }
    Ok(validator.children)
}

#[cfg(test)]
mod tests {
    use super::check_display;
    use serde_json::json;

    #[test]
    fn calendar_and_row_total_only_accept_their_declared_bindings() {
        let plan = json!({"view":{"totals":{"$":"rows","table":"t"}}});
        let check = |child| {
            check_display(
                &json!({"template":[{"tag":"p","attrs":{},"children":[child]}]}),
                &plan,
                None,
            )
            .is_ok()
        };
        assert!(check(
            json!({"op":"civilDate","value":{"op":"calendarField","field":"date"},"style":"medium"})
        ));
        assert!(check(
            json!({"op":"sumRows","array":{"slot":"totals"},"fields":["amount"]})
        ));
        assert!(!check(json!({"op":"calendarField","field":"principal"})));
        assert!(!check(
            json!({"op":"civilDate","value":0,"style":"relative"})
        ));
        assert!(!check(
            json!({"op":"sumRows","array":{"slot":"totals"},"fields":["amount","amount"]})
        ));
        assert!(!check(
            json!({"op":"sumRows","array":{"slot":"hidden"},"fields":["amount"]})
        ));
    }

    #[test]
    fn lazy_disclosure_requires_a_summary_before_deferred_content() {
        let panel = |tag, first| {
            json!({"template":[{
                "tag":tag,"attrs":{"data-mount-on-open":""},
                "children":[{"tag":first,"attrs":{},"children":["Show"]}]
            }]})
        };
        let plan = json!({"view":{}});
        assert!(check_display(&panel("details", "summary"), &plan, None).is_ok());
        assert!(check_display(&panel("details", "p"), &plan, None).is_err());
        assert!(check_display(&panel("div", "summary"), &plan, None).is_err());
    }

    #[test]
    fn native_integer_controls_bind_the_named_integer_argument() {
        let plan = json!({"events":{"log":[]}});
        for input_type in ["number", "date"] {
            let field = json!({"tag":"input","attrs":{"type":input_type,"name":"value"},
                               "field":"value","children":[]});
            let display = |kind: &str, field: &serde_json::Value| {
                json!({"verbs":{"log":{"args":{"value":{"type":kind}}}},"template":[
                    {"tag":"form","attrs":{},"action":{"verb":"log","args":{}},"children":[field]}]})
            };
            assert!(check_display(&display("integer", &field), &plan, None).is_ok());
            assert!(check_display(&display("string", &field), &plan, None).is_err());
            assert!(check_display(&json!({"template":[field]}), &plan, None).is_err());
            let mut renamed = field;
            renamed["attrs"]["name"] = json!("other");
            assert!(check_display(&display("integer", &renamed), &plan, None).is_err());
        }
    }

    #[test]
    fn ordered_list_only_uses_keyed_projected_arrays() {
        let rows = json!({"$":"rows","table":"options","project":["$key","title"]});
        let ranking = json!({"$":"sort","rows":{"$":"map","rows":rows,
            "value":{"$key":{"$":"item","field":"$key"}}}});
        let ranked = json!({"rows":{"slot":"ranking"},"order":{"slot":"options"},"key":"$key",
                            "item":{"tag":"li","attrs":{},"children":[{"slot":"rank"}]}});
        let display = json!({"template":[ranked]});
        assert!(
            check_display(
                &display,
                &json!({"view":{"ranking":ranking,"options":rows}}),
                None,
            )
            .is_ok()
        );
        for order in [
            json!(4),
            json!({"$":"rows","table":"options","project":["title"]}),
            json!({"$":"map","rows":rows,"value":{"$key":{"$":"item","field":"title"}}}),
        ] {
            assert!(
                check_display(
                    &display,
                    &json!({"view":{"ranking":ranking,"options":order}}),
                    None,
                )
                .is_err()
            );
        }
    }

    #[test]
    fn projected_text_keys_cannot_bind_actions_or_expose_generated_ids() {
        let plan = json!({"view":{"names":{"$":"rows","table":"roster","project":["name"]}}});
        let text = json!({"rows":{"slot":"names"},"key":"$key","textKey":"name",
                          "item":{"tag":"li","attrs":{},"children":[{"slot":"name"}]}});
        let valid = |node| check_display(&json!({"template":[node]}), &plan, None).is_ok();
        assert!(valid(text.clone()));
        let mut identity = text.clone();
        identity["textKey"] = json!("$key");
        identity["item"]["children"][0]["slot"] = json!("$key");
        assert!(!valid(identity));
        for change in [
            json!({"tag":"li","attrs":{"data-token":{"slot":"$key"}},"children":[{"slot":"name"}]}),
            json!({"tag":"li","attrs":{},"children":[{"slot":"$key"}]}),
            json!({"tag":"button","attrs":{"type":"button"},"children":[{"slot":"name"}],
                   "action":{"verb":"run","args":{}}}),
        ] {
            let mut invalid = text.clone();
            invalid["item"] = change;
            assert!(!valid(invalid));
        }
    }

    #[test]
    fn browser_activation_requires_native_action_metadata() {
        let plan = json!({"events":{"run":[]}});
        let base = json!({"tag":"button","attrs":{"type":"button"},"children":[],
                         "action":{"verb":"run","args":{},"activation":"browser"}});
        let display = |node| json!({"verbs":{"run":{"args":{}}},"template":[node]});
        assert!(check_display(&display(base.clone()), &plan, None).is_ok());
        for (path, value) in [
            ("/action/activation", json!("signed")),
            ("/action/local", json!(true)),
            ("/tag", json!("cf-button")),
            ("/attrs/data-browser-activation", json!("")),
        ] {
            let mut node = base.clone();
            let (parent, field) = path.rsplit_once('/').unwrap();
            node.pointer_mut(parent).unwrap()[field] = value;
            assert!(
                check_display(&display(node), &plan, None).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn effect_text_binds_one_slot_to_a_scheduled_loopback_export() {
        let slot = json!({"effectText":"send"});
        let plan = json!({"events":{"send":[{"op":"schedule","sink":"loopback"}]}});
        assert!(check_display(&json!({"template":[slot]}), &plan, None).is_ok());
        assert!(
            check_display(
                &json!({"template":[slot]}),
                &json!({"events":{"send":[]}}),
                None
            )
            .is_err()
        );
        assert!(check_display(&json!({"template":[slot,slot]}), &plan, None).is_err());
        assert!(
            check_display(
                &json!({"template":[{"effectText":"send","url":"https://example.test"}]}),
                &plan,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn refuses_unverified_elements_foreign_links_and_nonexported_events() {
        let plan = json!({"view":{"count":1},"events":{"run":[]}});
        for node in [
            json!({"tag":"script","attrs":{},"children":[]}),
            json!({"tag":"a","attrs":{"href":"https://external.invalid"},"children":[]}),
            json!({"tag":"p","attrs":{},"children":[{"slot":"missing"}]}),
            json!({"tag":"button","attrs":{"type":"button"},"children":[],"action":{"verb":"missing","args":{}}}),
        ] {
            assert!(check_display(&json!({"template":[node]}), &plan, None).is_err());
        }
        assert!(
            check_display(
                &json!({
                    "template":[{"tag":"p","attrs":{},"children":[{"slot":"count"}]}]
                }),
                &plan,
                None
            )
            .is_ok()
        );
    }

    #[test]
    fn checks_registered_text_input_form_argument_and_shape() {
        let plan = json!({"view":{"text":""},"events":{"add":[]}});
        let input = json!({"tag":"cf-input","attrs":{"name":"text","required":true},"children":[],"field":"text"});
        let display = |form, input, kind| {
            let template = if form {
                json!({"tag":"form","attrs":{},"children":[input],"action":{"verb":"add","args":{}}})
            } else {
                input
            };
            json!({"template":[template],"verbs":{"add":{"args":{"text":{"type":kind}}}}})
        };
        assert!(check_display(&display(true, input.clone(), "string"), &plan, None).is_ok());
        assert!(check_display(&display(false, input.clone(), "string"), &plan, None).is_err());
        assert!(check_display(&display(true, input.clone(), "int"), &plan, None).is_err());
        let mut data_bound = input;
        data_bound["attrs"]["value"] = json!({"slot":"text"});
        assert!(check_display(&display(true, data_bound.clone(), "string"), &plan, None).is_ok());
        data_bound["attrs"]["value"] = json!({"slot":"missing"});
        assert!(check_display(&display(true, data_bound.clone(), "string"), &plan, None).is_err());
        data_bound["attrs"]["value"] = json!({"op":"add","args":[{"slot":"text"},"!"]});
        assert!(check_display(&display(true, data_bound, "string"), &plan, None).is_err());
    }

    #[test]
    fn shell_tabs_cannot_bind_an_action_or_destination() {
        let plan = json!({"view":{},"events":{}});
        let tab = json!({"tag":"a","attrs":{"data-shell-tab":"summary"},"children":["Summary"]});
        let check = |tab| check_display(&json!({"template":[tab]}), &plan, None).is_ok();
        assert!(check(tab.clone()));
        for (key, value) in [
            ("href", json!("#home")),
            ("target", json!("_blank")),
            ("data-shell-tab", json!({"slot":"value"})),
            ("data-shell-tab", json!("summary&instance=hidden")),
        ] {
            let mut invalid = tab.clone();
            invalid["attrs"][key] = value;
            assert!(!check(invalid));
        }
        let mut wrong_tag = tab;
        wrong_tag["tag"] = json!("button");
        assert!(!check(wrong_tag));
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
        assert!(check_display(&template(href.clone(), label), &plan, None).is_ok());
        assert!(
            check_display(
                &template(json!({"slot":"$key"}), json!("Link")),
                &plan,
                None
            )
            .is_err()
        );
        assert!(check_display(&template(href, json!({"match":"name"})), &plan, None).is_err());
    }

    #[test]
    fn presentation_wrappers_and_local_verbs_require_the_matching_builtin() {
        let plan = json!({"view":{},"events":{}});
        let draft = json!({"template":[{
            "presentation":"fabrichat",
            "children":[{"rows":{"slot":"threads"},"key":"$key","item":{
                "tag":"button","attrs":{"type":"button"},"children":[{"slot":"replyLabel"}],
                "action":{"verb":"toggleReply","args":{"row":{"slot":"$key"}},"local":true}
            }}]
        }]});
        assert!(check_display(&draft, &plan, Some("fabrichat")).is_ok());
        assert!(check_display(&draft, &plan, None).is_err());
        assert!(check_display(&draft, &plan, Some("topics")).is_err());
        let mut unknown = draft;
        unknown["template"][0]["children"][0]["item"]["action"]["verb"] = json!("file");
        assert!(check_display(&unknown, &plan, Some("fabrichat")).is_err());
    }

    #[test]
    fn external_links_are_limited_to_safe_archive_slots_on_the_topics_adapter() {
        let plan = json!({"view":{},"events":{}});
        let mut archived = json!({"template":[{
            "presentation":"topics",
            "children":[{"rows":{"slot":"detail"},"key":"$key","item":{
                "rows":{"slot":"archiveLinks"},"key":"$key","item":{
                    "tag":"a",
                    "attrs":{"href":{"slot":"safeUrl"},"data-external-link":"",
                             "target":"_blank","rel":"noopener noreferrer"},
                    "children":[{"slot":"linkLabel"}]
                }
            }}]
        }]});
        assert!(check_display(&archived, &plan, Some("topics")).is_ok());
        assert!(check_display(&archived, &plan, None).is_err());
        archived["template"][0]["children"][0]["item"]["item"]["attrs"]["href"] =
            json!({"slot":"linkLabel"});
        assert!(check_display(&archived, &plan, Some("topics")).is_err());
    }

    #[test]
    fn refuses_unbounded_template_descriptions() {
        let plan = json!({});
        assert!(
            check_display(&json!({"template":vec![json!("text");1_025]}), &plan, None).is_err()
        );
        let mut nested = json!("label");
        for _ in 0..24 {
            nested = json!({"tag":"div","attrs":{},"children":[nested]});
        }
        assert!(check_display(&json!({"template":[nested]}), &plan, None).is_err());
    }

    #[test]
    fn child_verbs_can_only_read_and_write_the_bound_row() {
        let owner = json!({"$":"arg","name":"owner"});
        let plan = json!({
            "view":{"items":{"$":"rows","table":"items","project":["$key","done"]}},
            "tables":{"items":{"read":"issuer","write":"issuer","fields":{"issuer":"string","done":"boolean"}}},
            "events":{"complete":[{"op":"put","table":"items","key":owner,
                "fields":{"done":{"$":"get","table":"items","key":owner,"field":"done"}}}]}
        });
        let button = json!({"tag":"button","attrs":{"type":"button"},"children":[],
            "action":{"verb":"complete","args":{}}});
        let template = json!({
            "verbs":{"complete":{"args":{"owner":{"required":true,"type":"string"}}}},
            "template":[{"rows":{"slot":"items"},"key":"$key","item":{
                "child":{"site":"Item","collection":"items","verb":"complete","owner":"owner"},
                "item":button
            }}]
        });
        assert_eq!(
            check_display(&template, &plan, None).unwrap()["complete"].site,
            "Item"
        );
        let mut missing_item = template.clone();
        missing_item["template"][0]["item"]
            .as_object_mut()
            .unwrap()
            .remove("item");
        assert!(check_display(&missing_item, &plan, None).is_err());
        let mut other_write = plan.clone();
        other_write["events"]["complete"][0]["key"] = json!("neighbor");
        assert!(check_display(&template, &other_write, None).is_err());
        let mut other_read = plan.clone();
        other_read["events"]["complete"][0]["fields"]["done"]["key"] = json!("neighbor");
        assert!(check_display(&template, &other_read, None).is_err());
        let mut outside = template.clone();
        outside["template"].as_array_mut().unwrap().push(button);
        assert!(check_display(&outside, &plan, None).is_err());
        let mut supplied = template;
        supplied["template"][0]["item"]["item"]["action"]["args"]["owner"] = json!("neighbor");
        assert!(check_display(&supplied, &plan, None).is_err());
    }
}
