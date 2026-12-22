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
    matches!(e.callable, Some(Callable::Meets | Callable::AtCommit))
        && scope.verbs.contains(&(
            d.origin(&e.name).map_or(d.lineage, |o| o.lineage).0,
            e.name.clone(),
        ))
        && !e.requirements.iter().any(|r| match r.as_str() {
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
            t => inside && handle_kind(t).is_some(),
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

/// The kind of handle a position of type `t` takes: a row, an instance, or a
/// file of the session, which the provider stores in the space before the
/// call.
pub(super) fn handle_kind(t: &Type) -> Option<&'static str> {
    match t {
        Type::Instance(_) => Some("instance"),
        Type::Reference(_) => Some("row"),
        Type::Scalar(s) if s == "blob" => Some(FILE_KIND),
        _ => None,
    }
}

/// The schema of a position that takes a handle of `kind`, which the loop
/// resolves at `path`, or an index into the separate handle array.
fn handle(kind: &str, path: &str, refs: &mut Vec<ReferencePosition>, indirect: bool) -> Value {
    if indirect {
        return json!({"type":"integer","minimum":0,"description":format!("Index of a {kind} in handles")});
    }
    refs.push(ReferencePosition {
        pointer: path.into(),
        kind: Some(kind.into()),
    });
    json!({"type":"string","description":format!("A {kind} handle")})
}

fn schema(t: &Type, path: &str, refs: &mut Vec<ReferencePosition>, indirect: bool) -> Value {
    if let Some(kind) = handle_kind(t) {
        return handle(kind, path, refs, indirect);
    }
    match t {
        Type::Record(fs) => record(fs, path, refs, indirect),
        Type::Union(fs) => json!({"anyOf":fs.iter().map(|f| {
            if f.ty.is_null() || t.beside_null().is_some() {schema(&f.ty, path, refs, indirect)}
            else if matches!(&f.ty, Type::Scalar(s) if s=="unit") {json!({"const":f.name})}
            else { record(std::slice::from_ref(f), path, refs,indirect) }
        }).collect::<Vec<_>>()}),
        Type::Optional(t) => json!({"anyOf":[schema(t,path,refs,indirect),{"type":"null"}]}),
        Type::Array(t) => json!({"type":"array","items":schema(t,path,refs,indirect)}),
        // A reference or an instance takes a handle, described above, and an
        // opened value takes nothing.
        Type::Reference(_) | Type::Instance(_) | Type::Opened(_) => json!(false),
        Type::Scalar(s) => match s.as_str() {
            "value" => json!(true),
            "bool" | "boolean" => json!({"type":"boolean"}),
            "int" | "time" | "date" | "enum" => json!({"type":"integer"}),
            "number" => json!({"type":"number"}),
            "null" | "unit" | "undefined" => json!({"type":"null"}),
            "record" => json!({"type":"object"}),
            s if s.starts_with("decimal(") => json!({"type":"object"}),
            _ => json!({"type":"string"}),
        },
    }
}

pub(super) fn description(d: &Described) -> Result<Label> {
    match &d.existence {
        Some(observation) => Ok(observation.label.clone().into()),
        None if d.lineage.0 == *b"commonfabric-space-instance-v001" => Ok(Label::default()),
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

impl Catalog {
    pub async fn open(client: &mut Client, target: &Address, scope: &Scope) -> Result<Self> {
        let space = space(target)?;
        let admin = client.describe_labeled(&space).await?;
        let mut catalog = Self {
            tools: BTreeMap::new(),
            exports: BTreeMap::new(),
            origins: None,
            address: target.clone(),
            plan: [0; 32],
            space_plan: admin.plan_hash.0,
        };
        let window = client.retry_window_ms;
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
        for e in &admin.exports {
            if !allowed(e, &admin, scope)
                || !matches!(
                    e.name.as_str(),
                    "instantiate" | "bind" | "name" | "remove" | "instances"
                )
            {
                continue;
            }
            let name = format!("fabric_{}", e.name);
            let mut item = describe(e, &name, Label::default(), window)?;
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
        catalog.refresh(client, target, scope, true).await?;
        Ok(catalog)
    }

    /// Keeps the original names. Removed tools retain their descriptors so
    /// their calls can report plan-changed for the rest of this session.
    pub async fn refresh(
        &mut self,
        client: &mut Client,
        target: &Address,
        scope: &Scope,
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
        let label = description(&d)?;
        self.address = address;
        self.plan = d.plan_hash.0;
        let mut changed = vec![];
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
            let mut item = describe(e, &name, label.clone(), client.retry_window_ms)?;
            item.descriptor.title = e.name.clone();
            if exports.insert(name.clone(), e.clone()).is_some() {
                return Err("Ambiguous Fabric export".into());
            }
            self.tools.insert(name, item.clone());
            changed.push(item);
        }
        self.origins = d.origins;
        self.exports = exports;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_blob_argument_takes_a_file_handle() {
        let field = |name: &str, ty| Field {
            id: 1,
            name: name.into(),
            ty,
            optional: false,
            label: String::new(),
        };
        let blob = || Type::Scalar("blob".into());
        let mut refs = vec![];
        let input = schema(
            &Type::Record(vec![
                field("picture", blob()),
                field("note", Type::Scalar("record".into())),
            ]),
            "",
            &mut refs,
            false,
        );
        assert_eq!(input["properties"]["picture"]["type"], "string");
        assert_eq!(input["properties"]["note"]["type"], "object");
        assert_eq!(
            refs,
            [ReferencePosition {
                pointer: "/picture".into(),
                kind: Some(FILE_KIND.into()),
            }]
        );
        let rows = Type::Array(Box::new(Type::Record(vec![field("picture", blob())])));
        assert!(indexed(&rows));
        assert!(!indexed(&Type::Array(Box::new(blob()))));
        let input = schema(&rows, "", &mut vec![], true);
        assert_eq!(input["items"]["properties"]["picture"]["type"], "integer");
    }
}
