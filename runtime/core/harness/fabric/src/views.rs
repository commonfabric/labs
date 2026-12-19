//! Carries projection labels and separates released references from the
//! model view. The loop supplies handles at the resulting JSON Pointers.

use commonfabric_core_client::{Delivery, Edit, Read};
use commonfabric_core_kernel::join_labels;
use commonfabric_core_protocol::describe::Type;

use super::*;

pub(super) fn join(a: &Label, b: &Label) -> Label {
    if a == b {
        return a.clone();
    }
    Label(join_labels(&a.0, &b.0))
}

pub(super) fn refer(
    out: &mut ToolOutcome,
    path: String,
    identity: String,
    kind: &str,
    label: &Label,
) -> Result<()> {
    let address = parse_lenient(&identity, None)?;
    if !matches!(address.entity(), Some(Entity::Row(_))) || !address.tokens().is_empty() {
        return Err("Expected a released row".into());
    }
    let index = out.referents.len().try_into()?;
    out.referents.push(Referent {
        space: address.space().map(str::to_owned),
        identity,
        kind: kind.into(),
        shape: kind.into(),
        label: Some(label.clone()),
    });
    out.view
        .get_or_insert_default()
        .field_referents
        .push(FieldReferent {
            pointer: path,
            referent: index,
        });
    Ok(())
}

fn instance_at(ty: &Type, value: &Value, pointer: &str) -> bool {
    match ty {
        Type::Instance(_) => pointer.is_empty(),
        Type::Optional(t) => instance_at(t, value, pointer),
        _ => {
            let Some(path) = pointer.strip_prefix('/') else {
                return false;
            };
            let (key, tail) = path.split_at(path.find('/').unwrap_or(path.len()));
            let child = match ty {
                Type::Array(element) => Some(element.as_ref()),
                Type::Record(fields) => fields
                    .iter()
                    .find(|f| key.parse::<u32>() == Ok(f.id))
                    .map(|f| &f.ty),
                Type::Union(fields) if key == "value" => {
                    fields.iter().find(|f| value["tag"] == f.id).map(|f| &f.ty)
                }
                _ => None,
            };
            child
                .zip(value.pointer(&format!("/{key}")))
                .is_some_and(|(t, v)| instance_at(t, v, tail))
        }
    }
}

/// Substitute only the typed reference positions, even if another text
/// field happens to contain the same address.
pub(super) fn redact(
    value: &mut Value,
    base: &str,
    pointers: Vec<String>,
    ty: Option<&Type>,
    field: Option<&client::Field>,
    label: &Label,
    out: &mut ToolOutcome,
) -> Result<()> {
    for pointer in pointers {
        let instance = ty.is_some_and(|t| instance_at(t, value, &pointer));
        let slot = value.pointer_mut(&pointer).ok_or("Missing reference")?;
        let id = slot
            .take()
            .as_str()
            .ok_or("Expected row address")?
            .to_owned();
        let kind = if instance { "instance" } else { "row" };
        let address = parse_lenient(&id, None)?;
        refer(out, format!("{base}{pointer}"), id, kind, label)?;
        if !instance
            && let Some(Entity::Row(row)) = address.entity()
            && let Some(relation) = field.and_then(|f| f.references.get(row))
            && let Some(r) = out.referents.last_mut()
        {
            r.shape = format!("relation/{}", relation.0);
        }
    }
    Ok(())
}

fn projection(
    address: &Address,
    pages: Vec<Delivery>,
    schema: Option<&Type>,
    delegate: Option<Id>,
    ceiling: &Label,
) -> Result<ToolOutcome> {
    let mut rows = Vec::new();
    let mut out = ToolOutcome::of(Disposition::Ok);
    let mut labels = Vec::new();
    let mut raw = vec![];
    for delivery in pages {
        let mut updates = delivery.json["edits"]
            .as_array()
            .ok_or("Missing edits")?
            .iter()
            .filter(|e| e["op"] == "update");
        for edit in delivery.changes.values().flatten() {
            match edit {
                Edit::Existence(label) => labels.push(Label(label.clone())),
                Edit::Update {
                    id, label, fields, ..
                } => {
                    let row_label = label.clone().ok_or("Missing baseline row label")?;
                    let label = fields.values().flatten().flat_map(|f| &f.labels).fold(
                        row_label,
                        |l, b| if l == *b { l } else { join_labels(&l, b) },
                    );
                    let label = Label(label);
                    // The delegate comparison influences even an empty listing.
                    labels.push(label.clone());
                    let item = updates.next().ok_or("Missing update")?;
                    let mut data = item["fields"].clone();
                    if let Some(delegate) = delegate {
                        if data["7"] != hex::encode(delegate) {
                            continue;
                        }
                        data = json!({"lineage":data["2"],"created_at":data["5"],"root":data["6"]});
                    }
                    let path = format!("/rows/{}", rows.len());
                    let identity =
                        client::at(address, Entity::Row(*id.as_bytes()), vec![])?.to_string();
                    let kind = if delegate.is_some() {
                        "instance"
                    } else {
                        "row"
                    };
                    refer(&mut out, format!("{path}/{kind}"), identity, kind, &label)?;
                    if delegate.is_none() {
                        for (key, field) in fields {
                            if let Some(v) = field.as_ref().and_then(|f| f.value.as_ref()) {
                                redact(
                                    &mut data[key.to_string()],
                                    &format!("{path}/fields/{key}"),
                                    client::reference_paths(v),
                                    match schema {
                                        Some(Type::Record(fields)) => {
                                            fields.iter().find(|f| f.id == *key).map(|f| &f.ty)
                                        }
                                        _ => None,
                                    },
                                    field.as_ref(),
                                    &label,
                                    &mut out,
                                )?;
                            }
                        }
                    }
                    rows.push(json!({(kind):null,"fields":data}));
                }
                _ => {}
            }
        }
        raw.push(delivery.json);
    }
    out.label = Some(
        labels
            .into_iter()
            .reduce(|a, b| join(&a, &b))
            .unwrap_or_else(|| ceiling.clone()),
    );
    out.view.get_or_insert_default().fields = Some(json!({"rows":rows}));
    out.raw = Some(Content::Inline(Value::Array(raw)));
    Ok(out)
}

fn invalid() -> client::Failure {
    client::usage("Expected a handle in a reference position")
}

/// A target tool uses resolved reference positions. A generic tool uses
/// indexes into its separate, loop-resolved handle array.
fn references(
    ty: &Type,
    value: &mut Value,
    path: &str,
    call: Call<'_>,
    generic: bool,
) -> Result<()> {
    match ty {
        Type::Reference(_) | Type::Instance(_) => {
            let pointer = if generic {
                format!("/handles/{}", value.as_u64().ok_or_else(invalid)?)
            } else {
                path.into()
            };
            let r = &call
                .references
                .iter()
                .find(|r| r.pointer == pointer)
                .ok_or_else(invalid)?
                .referent;
            *value = match ty {
                Type::Reference(_) if r.kind == "row" => {
                    // The descriptor names a row type. Only the server's
                    // projection states which relation this row belongs to.
                    let relation = r
                        .shape
                        .strip_prefix("relation/")
                        .and_then(|s| s.parse::<u32>().ok())
                        .ok_or_else(invalid)?;
                    json!({"relation":relation,"address":r.identity})
                }
                Type::Instance(_) if r.kind == "instance" => json!(r.identity),
                _ => return Err(invalid().into()),
            };
        }
        Type::Optional(t) if !value.is_null() => references(t, value, path, call, generic)?,
        Type::Record(fs) | Type::Union(fs) => {
            for f in fs {
                if let Some(v) = value.get_mut(&f.name) {
                    references(&f.ty, v, &catalog::child(path, &f.name), call, generic)?;
                }
            }
        }
        Type::Array(t) => {
            for (i, v) in value
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .enumerate()
            {
                references(t, v, &format!("{path}/{i}"), call, generic)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn arguments(call: Call<'_>, e: &Export, generic: bool) -> Result<Value> {
    let mut args = if generic {
        call.input.get("args").cloned().unwrap_or(json!({}))
    } else {
        call.input.clone()
    };
    let params = Type::Record(e.parameters.clone());
    references(
        e.event.as_ref().unwrap_or(&params),
        &mut args,
        "",
        call,
        generic,
    )?;
    Ok(args)
}

pub(super) fn instance(call: Call<'_>, field: &str) -> Result<Address> {
    let r = call
        .references
        .iter()
        .find(|r| r.pointer == format!("/{field}"))
        .ok_or_else(invalid)?;
    let address = parse_lenient(&r.referent.identity, None)?;
    if !matches!(address.entity(), Some(Entity::Row(_))) || !address.tokens().is_empty() {
        return Err(invalid().into());
    }
    Ok(address)
}

impl Engine {
    pub async fn read(
        &mut self,
        base: &Address,
        e: &Export,
        args: Value,
        listing: bool,
    ) -> Result<ToolOutcome> {
        let address = export(base, &e.name)?;
        let parameters = self.client.parameters(&address, e, &args).await?;
        let count = self.client.limits.window.min(100);
        let mut after = None;
        let mut seen = std::collections::BTreeSet::new();
        let mut pages = Vec::new();
        loop {
            let page = self
                .client
                .read_labeled(
                    &address,
                    Read {
                        parameters: parameters.clone(),
                        count: listing.then_some(count),
                        after,
                        ..Default::default()
                    },
                )
                .await?;
            // Page through the unfiltered catalog. A full page may contain
            // no instances made by this agent.
            let placed = page
                .changes
                .values()
                .flatten()
                .filter_map(|edit| match edit {
                    Edit::Place { id, at } => Some((*at, *id.as_bytes())),
                    _ => None,
                })
                .collect::<Vec<_>>();
            pages.push(page);
            if !listing || placed.len() < count as usize {
                break;
            }
            let (_, next) = placed.into_iter().max().ok_or("Missing catalog cursor")?;
            if !seen.insert(next) {
                return Err("Repeated catalog cursor".into());
            }
            after = Some(next);
        }
        projection(
            &address,
            pages,
            e.rows.as_ref(),
            listing.then_some(self.delegate),
            &self.ceiling,
        )
    }

    pub async fn generic_read(&mut self, call: Call<'_>) -> Result<ToolOutcome> {
        let reference = &call
            .references
            .iter()
            .find(|r| r.pointer == "/target")
            .ok_or_else(invalid)?
            .referent;
        let addr = parse_lenient(&reference.identity, None)?;
        let Some(Entity::Row(id)) = addr.entity() else {
            return Err(invalid().into());
        };
        let (base, name, row) = match reference.kind.as_str() {
            "collection" if addr.tokens().len() == 1 => (
                client::at(&addr, Entity::Row(*id), vec![])?,
                addr.tokens()[0].as_str(),
                false,
            ),
            _ if !addr.tokens().is_empty() => return Err(invalid().into()),
            "row" => (space(&addr)?, "row", true),
            "instance" => (
                addr.clone(),
                call.input["query"].as_str().ok_or_else(invalid)?,
                false,
            ),
            _ => return Err(invalid().into()),
        };
        let d = self.client.describe_labeled(&base).await?;
        let e = d
            .exports
            .iter()
            .find(|e| {
                e.kind != ExportKind::Verb && e.name == name && catalog::allowed(e, &d, &self.scope)
            })
            .ok_or_else(invalid)?;
        let args = if row {
            let Some(Entity::Row(id)) = addr.entity() else {
                return Err(invalid().into());
            };
            json!({"reference":hex::encode(id)})
        } else {
            arguments(call, e, true)?
        };
        let description = catalog::description(&d)?;
        let mut out = self.read(&base, e, args, false).await?;
        out.label = Some(join(
            out.label.as_ref().unwrap_or(&self.ceiling),
            &description,
        ));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_protocol::{
        payload::{decode_projection, evidence},
        wire::Writer,
    };

    #[test]
    fn t_tool_4_nested_references_keep_their_instance_kind_and_row_relation() {
        use commonfabric_core_protocol::{
            describe::Field, outcome::Value as Data, payload::server,
        };
        let mut w = Writer::payload();
        for word in [0, 1, 7, 0, 1] {
            w.u32(word).unwrap();
        }
        w.byte(2).unwrap();
        w.bytes(&[1; 32]).unwrap();
        w.byte(1).unwrap();
        w.u32(0).unwrap();
        evidence::encode(&mut w, &client::Label::default()).unwrap();
        w.u32(2).unwrap();
        for i in 2..=3u8 {
            w.u32(i.into()).unwrap();
            w.bytes(&[1, 0, 1]).unwrap();
            server::values(&mut w, &Data::Array(vec![Some(Data::Ref([i; 32]))]), 0).unwrap();
            w.u32(0).unwrap();
            if i == 2 {
                w.u32(1).unwrap();
                w.bytes(&[i; 32]).unwrap();
                w.u32(37).unwrap();
            } else {
                w.u32(0).unwrap();
            }
        }
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let addr = |n| {
            client::at(&space, Entity::Row([n; 32]), vec![])
                .unwrap()
                .to_string()
        };
        let page = Delivery {
            changes: decode_projection(&w.finish(), false).unwrap(),
            json: json!({"edits":[{"op":"update","fields":{"2":[addr(2)],"3":[addr(3)]}}]}),
        };
        let field = |id, ty| Field {
            id,
            ty: Type::Array(Box::new(ty)),
            name: format!("field{id}"),
            label: String::new(),
            optional: false,
        };
        let schema = Type::Record(vec![
            field(2, Type::Reference(5)),
            field(3, Type::Instance(7)),
        ]);
        let out = projection(&space, vec![page], Some(&schema), None, &Label::default()).unwrap();
        assert_eq!(out.referents[1].shape, "relation/37");
        assert_eq!(out.referents[2].kind, "instance");
    }

    #[test]
    fn t_tool_17_20_an_excluded_instance_taints_the_listing() {
        use commonfabric_core_protocol::{outcome::Value as Data, payload::server};

        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let private = |seed| {
            let mut label = Label::default();
            let user = SigningKey::from_seed(&[seed; 32]);
            label
                .0
                .confidentiality
                .push(vec![Atom::User(user.did().to_string())]);
            label
        };
        let row = private(1);
        let delegate = private(2);
        let mut w = Writer::payload();
        for word in [0, 1, 4, 0, 1] {
            w.u32(word).unwrap();
        }
        w.byte(2).unwrap();
        w.bytes(&[8; 32]).unwrap();
        w.byte(1).unwrap();
        w.u32(0).unwrap();
        evidence::encode(&mut w, &row.0).unwrap();
        w.u32(1).unwrap();
        w.u32(7).unwrap();
        w.bytes(&[1, 0, 1]).unwrap();
        server::values(&mut w, &Data::Bytes([4; 32].to_vec()), 0).unwrap();
        w.u32(1).unwrap();
        w.u32(1).unwrap();
        evidence::encode(&mut w, &delegate.0).unwrap();
        w.u32(0).unwrap();
        let page = Delivery {
            changes: decode_projection(&w.finish(), false).unwrap(),
            json: json!({"edits":[{"op":"update","fields":{"7":hex::encode([4;32])}}]}),
        };
        let out = projection(&space, vec![page], None, Some([5; 32]), &Label::default()).unwrap();
        assert!(out.referents.is_empty());
        assert_eq!(out.view.unwrap().fields, Some(json!({"rows":[]})));
        assert_eq!(out.label, Some(join(&row, &delegate)));
    }

    #[test]
    fn t_tool_4_a_read_joins_the_labels_of_both_rows() {
        let mut w = Writer::payload();
        for word in [0, 1, 7, 0, 2] {
            w.u32(word).unwrap();
        }
        let mut labels = vec![];
        for i in 0..2u8 {
            let person = SigningKey::from_seed(&[i; 32]);
            let mut label = Label::default();
            label
                .0
                .confidentiality
                .push(vec![Atom::User(person.did().to_string())]);
            w.byte(2).unwrap();
            w.bytes(&[i; 32]).unwrap();
            w.byte(1).unwrap();
            w.u32(i.into()).unwrap();
            evidence::encode(&mut w, &label.0).unwrap();
            w.u32(0).unwrap();
            labels.push(label);
        }
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let page = Delivery {
            changes: decode_projection(&w.finish(), false).unwrap(),
            json: json!({"edits":[{"op":"update","fields":{}},{"op":"update","fields":{}}]}),
        };
        let out = projection(&space, vec![page], None, None, &Label::default()).unwrap();
        assert_eq!(out.label, Some(join(&labels[0], &labels[1])));
        assert_eq!(out.referents.len(), 2);
        for (r, label) in out.referents.iter().zip(labels) {
            assert_eq!(r.label, Some(label));
        }
    }
}
