//! Derives the fixed tool set and each call's argument contract from READ-4.

use commonfabric_core_identity::Role;
use commonfabric_core_protocol::describe::{Callable, Field, Type};

use super::*;

pub(super) struct Catalog {
    pub tools: BTreeMap<String, DescribedTool>,
    pub exports: BTreeMap<String, Export>,
    pub address: Address,
    pub plan: Id,
    pub origins: Option<BTreeMap<String, commonfabric_core_protocol::describe::ExportOrigin>>,
    pub space_plan: Id,
    /// The label of the target instance and of what its space governs, as of
    /// the last description.
    pub label: Label,
}

pub(super) fn effect(e: &Export) -> ToolEffect {
    if e.kind != ExportKind::Verb {
        ToolEffect::Read
    } else if e
        .effects
        .iter()
        .all(|s| matches!(s.as_str(), "read" | "write" | "create" | "remove"))
    {
        ToolEffect::Change
    } else {
        ToolEffect::External
    }
}

pub(super) fn allowed(e: &Export, d: &Described, scope: &Scope) -> bool {
    if e.kind != ExportKind::Verb {
        return scope.role >= Role::Reader;
    }
    matches!(e.callable, Some(Callable::Meets | Callable::AtCommit)) && delegated(e, d, scope)
}

fn delegated(e: &Export, d: &Described, scope: &Scope) -> bool {
    scope.verbs.contains(&(
        d.origin(&e.name).map_or(d.lineage, |o| o.lineage).0,
        e.name.clone(),
    )) && !e.requirements.iter().any(|r| match r.as_str() {
        "owner" => scope.role < Role::Owner,
        "writer" => scope.role < Role::Writer,
        _ => false,
    })
}

/// The name of the input that continues a read. It is no parameter's name.
pub(super) fn more(parameters: &[Field]) -> String {
    let mut name = String::from("more");
    while parameters.iter().any(|f| f.name == name) {
        name.push('_');
    }
    name
}

/// The input that continues a read, and the position of its handle.
fn continues(name: &str) -> (Value, ReferencePosition) {
    (
        json!({"type":"string","description":
            "Shows the rows that follow a result. Pass the handle that result gave here, with its other arguments unchanged."}),
        ReferencePosition {
            pointer: child("", name),
            kind: Some(views::PAGE.into()),
        },
    )
}

/// JSON Pointer for a field, including field names containing separators.
pub(super) fn child(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

// A JSON Pointer names a fixed position or a final list of handles.
// References inside a repeated record need separate, indexed handles.
pub(super) fn indexed(ty: &Type) -> bool {
    fn nested(t: &Type, repeated: bool, inside: bool) -> bool {
        if let Some(case) = t.beside_null() {
            return nested(&case.ty, repeated, inside);
        }
        match t {
            Type::Array(t) => nested(t, true, inside || repeated),
            Type::Record(fs) | Type::Union(fs) => fs
                .iter()
                .any(|f| nested(&f.ty, repeated, inside || repeated)),
            Type::Optional(t) => nested(t, repeated, inside),
            Type::Instance(_) | Type::Reference(_) => inside,
            _ => false,
        }
    }
    nested(ty, false, false)
}

pub(super) fn record(
    fields: &[Field],
    path: &str,
    refs: &mut Vec<ReferencePosition>,
    indirect: bool,
) -> Value {
    let mut properties = Map::new();
    let mut required = vec![];
    for f in fields {
        properties.insert(
            f.name.clone(),
            schema(&f.ty, &child(path, &f.name), refs, indirect),
        );
        if !f.optional {
            required.push(&f.name);
        }
    }
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn schema(t: &Type, path: &str, refs: &mut Vec<ReferencePosition>, indirect: bool) -> Value {
    match t {
        Type::Record(fs) => record(fs, path, refs, indirect),
        Type::Union(fs) => json!({"anyOf":fs.iter().map(|f| {
            if f.ty.is_null() || t.beside_null().is_some() {schema(&f.ty, path, refs, indirect)}
            else if matches!(&f.ty, Type::Scalar(s) if s=="unit") {json!({"const":f.name})}
            else { record(std::slice::from_ref(f), path, refs,indirect) }
        }).collect::<Vec<_>>()}),
        Type::Optional(t) => json!({"anyOf":[schema(t,path,refs,indirect),{"type":"null"}]}),
        Type::Array(t) => json!({"type":"array","items":schema(t,path,refs,indirect)}),
        Type::Reference(_) | Type::Instance(_) => {
            let kind = if matches!(t, Type::Instance(_)) {
                "instance"
            } else {
                "row"
            };
            if indirect {
                return json!({"type":"integer","minimum":0,"description":format!("Index of a {kind} in handles")});
            }
            refs.push(ReferencePosition {
                pointer: path.into(),
                kind: Some(kind.into()),
            });
            json!({"type":"string","description":format!("A {kind} handle")})
        }
        Type::Opened(_) => json!(false),
        Type::Scalar(s) => match s.as_str() {
            "value" => json!(true),
            "bool" | "boolean" => json!({"type":"boolean"}),
            "int" | "time" | "date" | "enum" => json!({"type":"integer"}),
            "number" => json!({"type":"number"}),
            "null" | "unit" | "undefined" => json!({"type":"null"}),
            "record" | "blob" => json!({"type":"object"}),
            s if s.starts_with("decimal(") => json!({"type":"object"}),
            _ => json!({"type":"string"}),
        },
    }
}

pub(super) fn description(d: &Described) -> Result<Label> {
    match &d.existence {
        Some(observation) => Ok(observation.label.clone().into()),
        None => Err("Missing instance existence label".into()),
    }
}

fn tool(
    name: &str,
    text: &str,
    schema: Value,
    effect: ToolEffect,
    window: u64,
) -> Result<DescribedTool> {
    Ok(DescribedTool {
        sink: None,
        label: Some(Label::default()),
        descriptor: ToolDescriptor {
            name: ToolName::new(name)?,
            title: name.into(),
            description: text.into(),
            input_schema: schema,
            effect,
            references: vec![],
            concurrent: false,
            repeatable_for_ms: (effect != ToolEffect::Read).then_some(window),
            runs_in: RunsIn::Service,
            owes: vec![],
            view_bytes: Some(views::VIEW_BYTES),
        },
    })
}

/// The most characters of a tool's name that every model service accepts.
const TOOL_NAME_LENGTH: usize = 64;

/// The name of the tool for an export (TOOL-14). It depends on the export's
/// name alone, so a new plan does not move a name that a profile allows to
/// another export. A name of the loop's or of this provider's own tools, or
/// one that no tool can have, is made readable and told apart by its digest.
fn tool_name(export: &str) -> String {
    let reserved = export.starts_with("fabric_") || LoopTool::named(export).is_some();
    if ToolName::matches(export) && export.len() <= TOOL_NAME_LENGTH && !reserved {
        return export.into();
    }
    let readable: String = export
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(38)
        .collect();
    let digest = Digest::of(export.as_bytes());
    format!("fabric_x_{readable}_{}", &digest.as_str()[..16])
}

fn describe(e: &Export, name: &str, label: Label, window: u64) -> Result<DescribedTool> {
    let mut refs = vec![];
    let input = if e.kind == ExportKind::Verb {
        let ty = e.event.as_ref().ok_or("Missing verb type")?;
        let indirect = indexed(ty);
        let args = schema(ty, "", &mut refs, indirect);
        if indirect {
            refs.push(ReferencePosition {
                pointer: "/handles".into(),
                kind: None,
            });
            json!({"type":"object","properties":{"args":args,"handles":{"type":"array","items":{"type":"string"}}},
                "required":["args","handles"],"additionalProperties":false})
        } else {
            args
        }
    } else {
        let mut input = record(&e.parameters, "", &mut refs, false);
        let more = more(&e.parameters);
        let (property, position) = continues(&more);
        input["properties"][more] = property;
        refs.push(position);
        input
    };
    let mut result = tool(
        name,
        &json!({"quoted":e.description.as_deref().unwrap_or(&e.name)}).to_string(),
        input,
        effect(e),
        window,
    )?;
    if e.needs_person {
        result
            .descriptor
            .description
            .push_str(" Proposes this action for review by a person.");
    }
    result.descriptor.references = refs;
    result.label = Some(label);
    Ok(result)
}

pub(super) fn other_tools(d: &Described, scope: &Scope) -> Vec<Value> {
    let mut items = vec![];
    for e in d.exports.iter().filter(|e| allowed(e, d, scope)) {
        let input = match &e.event {
            Some(t) => schema(t, "", &mut vec![], true),
            None => record(&e.parameters, "", &mut vec![], true),
        };
        items.push(
            json!({"name":e.name,"description":{"quoted":e.description},"input":input,
            "effect":effect(e),"needs_person":e.needs_person}),
        );
    }
    items
}

/// The exports of a space that are offered as tools.
const SPACE_TOOLS: [&str; 5] = ["instantiate", "bind", "name", "remove", "instances"];

impl Catalog {
    /// `governed` labels what the target's space governs, such as which verbs
    /// the space offers here.
    pub async fn open(
        client: &mut Client,
        target: &Address,
        scope: &Scope,
        governed: &Label,
    ) -> Result<Self> {
        let space = space(target)?;
        let admin = client.describe_labeled(&space).await?;
        let mut catalog = Self::for_space(target, admin, scope, governed, client.retry_window_ms)?;
        catalog
            .refresh(client, target, scope, governed, true)
            .await?;
        Ok(catalog)
    }

    /// The space tools stay fixed when the target pattern changes.
    fn for_space(
        target: &Address,
        admin: Described,
        scope: &Scope,
        governed: &Label,
        window: u64,
    ) -> Result<Self> {
        let mut catalog = Self {
            tools: BTreeMap::new(),
            exports: BTreeMap::new(),
            origins: None,
            address: target.clone(),
            plan: [0; 32],
            space_plan: admin.plan_hash.0,
            label: Label::default(),
        };
        for (name, text, props, required, effect, reference) in [
            (
                "fabric_describe",
                "Describe an instance.",
                json!({"instance":{"type":"string"}}),
                vec!["instance"],
                ToolEffect::Read,
                "instance",
            ),
            (
                "fabric_read",
                "Read a row or an instance query. In reference positions use an index into handles.",
                json!({"target":{"type":"string"},"query":{"type":"string"},"args":{"type":"object"},"handles":{"type":"array","items":{"type":"string"}}}),
                vec!["target"],
                ToolEffect::Read,
                "target",
            ),
            (
                "fabric_call",
                "First use fabric_describe, then call a described verb. In reference positions use an index into handles.",
                json!({"instance":{"type":"string"},"verb":{"type":"string"},"args":{"type":"object"},"handles":{"type":"array","items":{"type":"string"}}}),
                vec!["instance", "verb", "args"],
                ToolEffect::ByInput,
                "instance",
            ),
        ] {
            let mut item = tool(
                name,
                text,
                json!({"type":"object","properties":props,"required":required,"additionalProperties":false}),
                effect,
                window,
            )?;
            item.descriptor.references.push(ReferencePosition {
                pointer: format!("/{reference}"),
                kind: (reference == "instance").then(|| "instance".into()),
            });
            if props.get("handles").is_some() {
                item.descriptor.references.push(ReferencePosition {
                    pointer: "/handles".into(),
                    kind: None,
                });
            }
            if name == "fabric_read" {
                let (property, position) = continues("more");
                item.descriptor.input_schema["properties"]["more"] = property;
                item.descriptor.references.push(position);
            }
            catalog.tools.insert(name.into(), item);
        }
        if scope.role == Role::Owner && scope.verbs.contains(&(admin.lineage.0, "save".into())) {
            let save = tool(
                "fabric_save",
                "Save source modules. Supply the lock and revision for an update.",
                json!({
                    "type":"object","properties":{"entry":{"type":"string"},"modules":{"type":"object","additionalProperties":{"type":"string"}},"revision":{"type":"integer","minimum":1},"lock":{"type":"string"}},"required":["entry","modules"],"additionalProperties":false
                }),
                ToolEffect::Change,
                window,
            )?;
            catalog.tools.insert("fabric_save".into(), save);
        }
        // The configured target can be read-only while another space in
        // the delegation lets the person manage instances.
        let several = !matches!(&scope.spaces, commonfabric_core_identity::Covered::Only(ids) if ids.len() == 1);
        if several
            && scope.role == Role::Owner
            && !admin.exports.iter().any(|e| e.name == "instances")
        {
            let (property, position) = continues("more");
            let mut listing = tool(
                "fabric_instances",
                "List visible instances in delegated spaces.",
                json!({"type":"object","properties":{"more":property},"additionalProperties":false}),
                ToolEffect::Read,
                window,
            )?;
            listing.descriptor.references.push(position);
            listing.label = Some(governed.clone());
            catalog.tools.insert("fabric_instances".into(), listing);
        }
        for e in &admin.exports {
            let routed = several && matches!(e.name.as_str(), "bind" | "remove" | "name");
            let offered = if routed {
                delegated(e, &admin, scope)
            } else {
                allowed(e, &admin, scope)
            };
            if !offered || !SPACE_TOOLS.contains(&e.name.as_str()) {
                continue;
            }
            let name = format!("fabric_{}", e.name);
            let mut item = describe(e, &name, governed.clone(), window)?;
            if matches!(e.name.as_str(), "bind" | "remove" | "name") {
                let field = if e.name == "name" {
                    "entity"
                } else {
                    "instance"
                };
                item.descriptor.references.push(ReferencePosition {
                    pointer: format!("/{field}"),
                    kind: Some("instance".into()),
                });
            }
            let schema = &mut item.descriptor.input_schema;
            let pointer = match e.name.as_str() {
                "bind" => {
                    schema["properties"]["reference"] = json!({"type":"string","description":"An instance handle. Pass exactly one of binding and reference"});
                    schema["required"] = json!(["instance", "input"]);
                    "/reference"
                }
                "instantiate" => {
                    schema["properties"]["handles"] =
                        json!({"type":"array","items":{"type":"string"}});
                    schema["properties"]["references"] = json!({
                        "type":"object",
                        "description":"For an instance input, its input ID and an index into handles",
                        "additionalProperties":{"type":"integer","minimum":0}
                    });
                    "/handles"
                }
                _ => "",
            };
            if !pointer.is_empty() {
                item.descriptor.references.push(ReferencePosition {
                    pointer: pointer.into(),
                    kind: Some("instance".into()),
                });
            }
            catalog.tools.insert(name, item);
        }
        Ok(catalog)
    }

    /// Keeps the original names. Removed tools retain their descriptors so
    /// their calls can report plan-changed for the rest of this session.
    pub async fn refresh(
        &mut self,
        client: &mut Client,
        target: &Address,
        scope: &Scope,
        governed: &Label,
        initial: bool,
    ) -> Result<Vec<DescribedTool>> {
        client.clear_cache();
        let resolved = client.resolve(target).await?;
        let address = parse_lenient(
            resolved["address"]
                .as_str()
                .ok_or("Missing canonical target")?,
            None,
        )?;
        let d = client.describe_labeled(&address).await?;
        self.update(address, d, scope, governed, initial, client.retry_window_ms)
    }

    fn update(
        &mut self,
        address: Address,
        d: Described,
        scope: &Scope,
        governed: &Label,
        initial: bool,
        window: u64,
    ) -> Result<Vec<DescribedTool>> {
        let label = views::join(&description(&d)?, governed);
        self.address = address;
        self.plan = d.plan_hash.0;
        let mut changed = vec![];
        for verb in SPACE_TOOLS {
            if let Some(item) = self.tools.get_mut(&format!("fabric_{verb}"))
                && item.label.as_ref() != Some(governed)
            {
                item.label = Some(governed.clone());
                changed.push(item.clone());
            }
        }
        let mut exports = BTreeMap::new();
        for e in &d.exports {
            if !allowed(e, &d, scope) {
                continue;
            }
            let name = tool_name(&e.name);
            if !initial
                && !self
                    .exports
                    .get(&name)
                    .is_some_and(|old| old.kind == e.kind)
            {
                continue;
            }
            let mut item = describe(e, &name, label.clone(), window)?;
            item.descriptor.title = e.name.clone();
            if exports.insert(name.clone(), e.clone()).is_some() {
                return Err("Ambiguous Fabric export".into());
            }
            self.tools.insert(name, item.clone());
            changed.push(item);
        }
        self.label = label;
        self.origins = d.origins;
        self.exports = exports;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{described, field, people, sample, text};

    #[test]
    fn repeated_records_use_indexes_and_plain_arrays_use_handles() {
        let list = Type::Array(Box::new(Type::Reference(12)));
        assert!(!indexed(&list));
        let rows = Type::Array(Box::new(Type::Record(vec![Field {
            id: 1,
            name: "order".into(),
            ty: Type::Reference(12),
            optional: false,
            label: String::new(),
        }])));
        assert!(indexed(&rows));
        let input = schema(&rows, "", &mut vec![], true);
        assert_eq!(input["items"]["properties"]["order"]["type"], "integer");
    }

    #[test]
    fn t_tool_4_the_input_that_continues_a_read_is_no_parameter() {
        let parameter = |name: &str| Field {
            id: 0,
            name: name.into(),
            ty: Type::Scalar("string".into()),
            label: String::new(),
            optional: false,
        };
        assert_eq!(more(&["bread"].map(parameter)), "more");
        assert_eq!(more(&["more"].map(parameter)), "more_");
        assert_eq!(more(&["more_", "more"].map(parameter)), "more__");
    }

    #[test]
    fn t_tool_4_an_export_keeps_its_name_or_gets_a_readable_one_of_its_own() {
        let longest = "a".repeat(TOOL_NAME_LENGTH);
        for name in [
            "order",
            "addOrder",
            "AddOrder",
            "add_order",
            "x_1",
            &longest,
        ] {
            assert_eq!(tool_name(name), name);
        }
        let long = format!("{longest}a");
        let made = [
            "finish",
            "fabric_read",
            "_order",
            "$order",
            "2nd",
            "brötchen",
            "brätchen",
            "",
            &long,
            &format!("{long}a"),
        ]
        .map(tool_name);
        for name in &made {
            assert!(ToolName::matches(name), "{name}");
            assert!(name.len() <= TOOL_NAME_LENGTH, "{name}");
            assert!(name.starts_with("fabric_x_"), "{name}");
        }
        assert!(made[0].starts_with("fabric_x_finish_"));
        assert!(made[2].starts_with("fabric_x__order_"));
        assert_eq!(BTreeSet::from(made.clone()).len(), made.len());
    }

    fn verb(name: &str, event: Vec<Field>) -> Export {
        Export {
            event: Some(Type::Record(event)),
            effects: vec!["write".into()],
            callable: Some(Callable::Meets),
            ..sample(name, ExportKind::Verb)
        }
    }

    #[test]
    fn t_tool_4_each_type_has_a_schema_of_its_own() {
        let scalar = |name: &str| Type::Scalar(name.into());
        let made = |ty: &Type| schema(ty, "/at", &mut vec![], false);
        for (name, expected) in [
            ("value", json!(true)),
            ("bool", json!({"type":"boolean"})),
            ("time", json!({"type":"integer"})),
            ("number", json!({"type":"number"})),
            ("unit", json!({"type":"null"})),
            ("blob", json!({"type":"object"})),
            ("decimal(10,2)", json!({"type":"object"})),
            ("text", json!({"type":"string"})),
        ] {
            assert_eq!(made(&scalar(name)), expected, "{name}");
        }
        assert_eq!(made(&Type::Opened(Box::new(scalar("text")))), json!(false));
        let either = json!({"anyOf":[{"type":"string"},{"type":"null"}]});
        assert_eq!(made(&Type::Optional(Box::new(scalar("text")))), either);
        let nullable = [text(1, "text"), field(2, "null", scalar("null"))];
        assert_eq!(made(&Type::Union(nullable.into())), either);
        let cases = vec![field(1, "closed", scalar("unit")), text(2, "until")];
        let union = made(&Type::Union(cases));
        assert_eq!(union["anyOf"][0], json!({"const":"closed"}));
        assert_eq!(union["anyOf"][1]["required"], json!(["until"]));
    }

    #[test]
    fn t_tool_4_a_verb_takes_handles_where_its_type_has_references() {
        let label = people(&["did:ada"]);
        let mut order = verb(
            "order",
            vec![text(1, "bread"), field(2, "a/b", Type::Instance(1))],
        );
        order.needs_person = true;
        let made = describe(&order, "order", label.clone(), 1000).unwrap();
        assert_eq!(made.label, Some(label));
        let descriptor = made.descriptor;
        assert!(descriptor.description.contains("review by a person"));
        assert_eq!(descriptor.effect, ToolEffect::Change);
        assert_eq!(descriptor.repeatable_for_ms, Some(1000));
        let position = &descriptor.references[0];
        assert_eq!(position.pointer, "/a~1b");
        assert_eq!(position.kind.as_deref(), Some("instance"));

        let line = Type::Record(vec![field(3, "bread", Type::Reference(1))]);
        let lines = field(4, "lines", Type::Array(Box::new(line)));
        let made = describe(&verb("order", vec![lines]), "order", Label::default(), 1).unwrap();
        assert_eq!(made.descriptor.references.len(), 1);
        assert_eq!(made.descriptor.references[0].pointer, "/handles");
        let required = &made.descriptor.input_schema["required"];
        assert_eq!(required, &json!(["args", "handles"]));

        order.event = None;
        assert!(describe(&order, "order", Label::default(), 1).is_err());
    }

    #[test]
    fn t_tool_4_a_query_can_be_continued_and_changes_nothing() {
        let query = Export {
            parameters: vec![text(1, "more")],
            ..sample("orders", ExportKind::Query)
        };
        let made = describe(&query, "orders", Label::default(), 1000).unwrap();
        let descriptor = made.descriptor;
        assert_eq!(descriptor.effect, ToolEffect::Read);
        assert_eq!(descriptor.repeatable_for_ms, None);
        assert_eq!(descriptor.references[0].pointer, "/more_");
        assert_eq!(descriptor.input_schema["required"], json!(["more"]));
    }

    #[test]
    fn a_verb_with_an_effect_beyond_the_rows_is_external() {
        let mut order = verb("order", vec![]);
        assert_eq!(effect(&order), ToolEffect::Change);
        order.effects.push("fetch".into());
        assert_eq!(effect(&order), ToolEffect::External);
    }

    #[test]
    fn t_tool_14_only_verbs_that_the_scope_and_the_caller_meet_are_offered() {
        use commonfabric_core_identity::Covered;

        let order = verb("order", vec![field(1, "bread", Type::Reference(1))]);
        let owned = Export {
            requirements: vec!["owner".into()],
            ..verb("close", vec![])
        };
        let shared = Export {
            requirements: vec!["writer".into()],
            ..verb("rename", vec![])
        };
        let unmet = Export {
            callable: Some(Callable::DoesNotMeet),
            ..verb("audit", vec![])
        };
        let d = described(vec![
            sample("orders", ExportKind::Query),
            order,
            owned,
            shared,
            unmet,
        ]);
        let names = |scope: &Scope| {
            let tools = other_tools(&d, scope);
            let names = tools.iter().map(|t| t["name"].as_str().unwrap().to_owned());
            names.collect::<Vec<_>>()
        };
        let role = |role| Scope { role, ..Scope::ALL };
        assert_eq!(names(&Scope::ALL), ["orders", "order", "close", "rename"]);
        assert_eq!(names(&role(Role::Writer)), ["orders", "order", "rename"]);
        assert_eq!(names(&role(Role::Reader)), ["orders", "order"]);
        let one = Scope {
            verbs: Covered::Only(vec![(d.lineage.0, "close".into())]),
            ..Scope::ALL
        };
        assert_eq!(names(&one), ["orders", "close"]);
        let order = &other_tools(&d, &Scope::ALL)[1];
        assert_eq!(order["input"]["properties"]["bread"]["type"], "integer");
    }

    #[test]
    fn t_tool_20_management_uses_the_scope_even_when_the_target_is_read_only() {
        use crate::tests::{key, row};
        use commonfabric_core_identity::Covered;

        let target = row(1, 2);
        let managed = |name| Export {
            requirements: vec!["owner".into()],
            callable: None,
            ..verb(name, vec![])
        };
        let tools = |scope| {
            let admin = described(vec![
                managed("name"),
                managed("bind"),
                managed("remove"),
                managed("instantiate"),
            ]);
            Catalog::for_space(&target, admin, &scope, &Label::default(), 60_000)
                .unwrap()
                .tools
        };
        let many = tools(Scope::ALL);
        assert!(many.contains_key("fabric_instances"));
        assert_eq!(
            many["fabric_instances"].descriptor.references[0].pointer,
            "/more"
        );
        assert_eq!(
            many["fabric_name"].descriptor.references[0].pointer,
            "/entity"
        );
        assert_eq!(
            many["fabric_remove"].descriptor.references[0].pointer,
            "/instance"
        );
        assert_eq!(
            many["fabric_bind"].descriptor.references[1].pointer,
            "/reference"
        );
        assert!(!many.contains_key("fabric_instantiate"));
        let single = tools(Scope {
            spaces: Covered::Only(vec![key(1).did().clone()]),
            ..Scope::ALL
        });
        let reader = tools(Scope {
            role: Role::Reader,
            ..Scope::ALL
        });
        for name in [
            "fabric_instances",
            "fabric_name",
            "fabric_bind",
            "fabric_remove",
        ] {
            assert!(!single.contains_key(name));
            assert!(!reader.contains_key(name));
        }
        let limited = tools(Scope {
            verbs: Covered::Only(vec![([4; 32], "name".into())]),
            ..Scope::ALL
        });
        assert!(limited.contains_key("fabric_name"));
        assert!(!limited.contains_key("fabric_remove"));
    }

    #[test]
    fn t_tool_20_a_refresh_relabels_space_tools_and_keeps_only_known_target_exports() {
        use commonfabric_core_protocol::outcome::ObservationLabel;
        let target = crate::tests::row(1, 2);
        let admin = described(vec![
            sample("instances", ExportKind::View),
            verb("instantiate", vec![]),
        ]);
        let public = Label::default();
        let mut catalog = Catalog::for_space(&target, admin, &Scope::ALL, &public, 60_000).unwrap();
        let handles = &catalog.tools["fabric_instantiate"].descriptor.references;
        assert_eq!(handles[0].pointer, "/handles");
        let mut current = described(vec![
            sample("orders", ExportKind::View),
            verb("order", vec![]),
        ]);
        current.existence = Some(ObservationLabel {
            id: 1,
            label: public.0.clone(),
        });
        catalog
            .update(
                target.clone(),
                current.clone(),
                &Scope::ALL,
                &public,
                true,
                60_000,
            )
            .unwrap();
        assert_eq!(catalog.exports.len(), 2);
        current.exports[1] = verb("cancel", vec![]);
        let private = people(&["did:ana"]);
        let changed = catalog
            .update(target, current, &Scope::ALL, &private, false, 60_000)
            .unwrap();
        assert_eq!(changed.len(), 3);
        assert_eq!(catalog.tools["fabric_instances"].label, Some(private));
        assert!(catalog.exports.contains_key("orders"));
        assert!(!catalog.exports.contains_key("order"));
        assert!(!catalog.tools.contains_key("cancel"));
    }

    #[test]
    fn an_instance_without_a_stated_label_is_not_taken_for_public() {
        use commonfabric_core_protocol::outcome::ObservationLabel;

        let mut d = described(vec![]);
        assert!(description(&d).is_err());
        let label = people(&["did:ada"]);
        d.existence = Some(ObservationLabel {
            id: 1,
            label: label.0.clone(),
        });
        assert_eq!(description(&d).unwrap(), label);
    }
}
