//! Carries projection labels and separates released references from the
//! model view. The loop supplies handles at the resulting JSON Pointers.

use commonfabric_core_client::{Delivery, Edit, Read};
use commonfabric_core_kernel::join_labels;
use commonfabric_core_protocol::describe::Type;

use super::*;

/// The most bytes of a view that a model is shown.
pub(super) const VIEW_BYTES: u64 = 64 * 1024;

/// The bytes of a view kept free for what stands around its rows.
const AROUND_ROWS: usize = 1024;

/// The most rows that one result shows.
const PAGE_ROWS: usize = 100;

/// What a handle adds to the length of the `null` it takes the place of.
const HANDLE_BYTES: usize = 16;

/// The kind of the referent that continues a read.
pub(super) const PAGE: &str = "page";

/// The leading half of a row's identifier.
type RowKey = [u8; 16];

fn row_key(id: &Id) -> RowKey {
    std::array::from_fn(|i| id[i])
}

/// Reads the row keys that the identity of a page ends with.
fn rows_of(written: &str) -> Result<BTreeSet<RowKey>> {
    let bytes = hex::decode(written)?;
    Ok(bytes.as_chunks().0.iter().copied().collect())
}

/// A read that shows a list in parts. What continues it holds the rows it has
/// shown and no place in the list. A row that is added, removed, or moved
/// between two calls therefore causes no other row to be left out or to be
/// shown twice.
#[derive(Default)]
struct Reading {
    /// The start of the identity of what continues this read: a digest of the
    /// export's address and the arguments.
    prefix: String,
    /// The rows that earlier results showed.
    shown: BTreeSet<RowKey>,
    /// The label of the results that showed them. The rows can have changed
    /// or left since, and this result still depends on them.
    label: Option<Label>,
    /// The name of the input that continues the read.
    more: String,
    /// The input of the query.
    input: Value,
}

impl Reading {
    /// The read that a call begins or continues.
    fn of(
        references: &[Reference],
        address: &Address,
        parameters: &[u8],
        more: String,
        ceiling: &Label,
    ) -> Result<Self> {
        let query = [address.to_string().as_bytes(), b"\n", parameters].concat();
        let prefix = format!("{PAGE}:{}:", Digest::of(&query));
        let pointer = catalog::child("", &more);
        let (shown, label) = match references.iter().find(|r| r.pointer == pointer) {
            None => Default::default(),
            Some(Reference { referent, .. }) => {
                let Some(rows) = referent.identity.strip_prefix(&prefix) else {
                    return Err(client::usage(&format!(
                        "The handle in `{more}` continues a read of another query or with other arguments."
                    ))
                    .into());
                };
                let label = referent.label.as_ref().unwrap_or(ceiling);
                (rows_of(rows)?, Some(label.clone()))
            }
        };
        Ok(Self {
            prefix,
            shown,
            label,
            more,
            input: Value::Null,
        })
    }

    /// Adds to `out` what continues the read after the rows it has shown.
    fn follow(self, out: &mut ToolOutcome, fields: &mut Value) -> Result<()> {
        let rows = self.shown.into_iter().collect::<Vec<_>>().concat();
        fields["note"] = json!(format!(
            "More rows follow. To read them, repeat this call with `{}` from this result.",
            self.more
        ));
        fields[&self.more] = Value::Null;
        let referent = out.referents.len().try_into()?;
        out.referents.push(Referent {
            identity: format!("{}{}", self.prefix, hex::encode(rows)),
            kind: PAGE.into(),
            space: None,
            shape: PAGE.into(),
            label: None,
        });
        out.view
            .get_or_insert_default()
            .field_referents
            .push(FieldReferent {
                pointer: catalog::child("", &self.more),
                referent,
            });
        Ok(())
    }
}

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

/// The value with each text cut to `most` bytes.
fn shortened(value: &Value, most: usize) -> Value {
    match value {
        Value::String(text) if text.len() > most => {
            let mut end = most;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let whole = text.len();
            json!(format!(
                "{}\n[The text was cut: {end} of its {whole} bytes are shown.]",
                &text[..end]
            ))
        }
        Value::Array(items) => items.iter().map(|v| shortened(v, most)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(k, v)| (k.clone(), shortened(v, most)))
            .collect(),
        _ => value.clone(),
    }
}

fn part(out: &mut ToolOutcome, path: String, label: Label) {
    let index = out
        .labels
        .iter()
        .position(|held| *held == label)
        .unwrap_or_else(|| {
            out.labels.push(label);
            out.labels.len() - 1
        });
    out.parts.push(harness_records::OutcomePart {
        at: harness_records::PartPlace::Field(path),
        label: index as u32,
        origin: None,
    });
}

fn projection(
    address: &Address,
    pages: Vec<Delivery>,
    schema: Option<&Type>,
    delegate: Option<Id>,
    ceiling: &Label,
    mut reading: Reading,
) -> Result<ToolOutcome> {
    let mut rows = Vec::new();
    let mut free = VIEW_BYTES as usize - AROUND_ROWS;
    let mut full = false;
    let mut out = ToolOutcome::of(Disposition::Ok);
    let mut labels = Vec::from_iter(reading.label.take());
    let mut raw = vec![];
    let before = reading.shown.len() as u64;
    // The client reads a long query in several steps, and the space can change
    // between two of them.
    let position = |name| {
        let mut read = pages.iter().map(|p| p.json[name].as_u64());
        let first = read.next()?;
        first.filter(|_| read.all(|other| other == first))
    };
    let (position, user_position) = (position("position"), position("user_position"));
    // The listing projects only part of each instance record.
    let mut whole = delegate.is_none() && before == 0;
    for delivery in pages {
        let mut kept = Vec::new();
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
                    let label = Label(row_label);
                    let column = |key| {
                        fields
                            .get(&key)
                            .and_then(Option::as_ref)
                            .into_iter()
                            .flat_map(|f| &f.labels)
                            .map(|l| Label(l.clone()))
                            .reduce(|a, b| join(&a, &b))
                    };
                    // The instance count and continuation depend on every
                    // row read, including earlier rows and the lookahead.
                    // The creator mark has its own column label below.
                    if delegate.is_some() {
                        labels.push(label.clone());
                    }
                    let item = updates.next().ok_or("Missing update")?;
                    let key = row_key(id.as_bytes());
                    if full || reading.shown.contains(&key) {
                        continue;
                    }
                    let mut data = item["fields"].clone();
                    if let Some(delegate) = delegate {
                        data = json!({
                            "lineage": data["2"], "created_at": data["5"], "root": data["6"],
                            "made_by_agent": data["7"] == hex::encode(delegate)
                        });
                    }
                    if rows.len() == PAGE_ROWS {
                        full = true;
                        continue;
                    }
                    let path = format!("/rows/{}", rows.len());
                    let named = out.referents.len();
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
                                    &column(*key)
                                        .map_or_else(|| label.clone(), |l| join(&label, &l)),
                                    &mut out,
                                )?;
                            }
                        }
                    }
                    let row = |data| {
                        let mut row = json!({(kind):null,"fields":data});
                        if let Some(reasons) = item.get("unavailable") {
                            row["unavailable"] = reasons.clone();
                        }
                        row
                    };
                    let mut shown = row(data);
                    let mut parts = Vec::new();
                    for key in fields.keys() {
                        let name = match (delegate, key) {
                            (None, _) => key.to_string(),
                            (Some(_), 2) => "lineage".into(),
                            (Some(_), 5) => "created_at".into(),
                            (Some(_), 6) => "root".into(),
                            (Some(_), 7) => "made_by_agent".into(),
                            _ => continue,
                        };
                        let Some(field) = column(*key) else { continue };
                        for group in ["fields", "unavailable"] {
                            if shown[group].get(&name).is_some() {
                                parts.push((format!("/{group}/{name}"), field.clone()));
                            }
                        }
                    }
                    // The count on a page must not depend on a held value's
                    // length, or on the number of references inside it. Size
                    // the visible view, then restore held values uncut.
                    let mut hidden = Vec::new();
                    let mut mask = |pointer: &str| {
                        let slot = shown.pointer_mut(pointer).unwrap();
                        hidden.push((pointer.to_owned(), slot.take()));
                        *slot = json!({"withheld":"...................."});
                    };
                    if !commonfabric_core_kernel::within_ceiling(&label.0, &ceiling.0) {
                        mask("");
                    } else {
                        for (pointer, field) in &parts {
                            if !commonfabric_core_kernel::within_ceiling(&field.0, &ceiling.0) {
                                mask(pointer);
                            }
                        }
                    }
                    let count = out.view.as_ref().unwrap().field_referents[named..]
                        .iter()
                        .filter(|r| {
                            !hidden.iter().any(|(p, _)| {
                                r.pointer
                                    .strip_prefix(&path)
                                    .and_then(|s| s.strip_prefix(p.as_str()))
                                    .is_some_and(|s| s.is_empty() || s.starts_with('/'))
                            })
                        })
                        .count();
                    let size = |row: &Value| row.to_string().len() + 1 + HANDLE_BYTES * count;
                    whole &= item.get("unavailable").is_none();
                    let mut keep = out.referents.len();
                    if size(&shown) > free {
                        whole = false;
                        if rows.is_empty() {
                            // A row larger than a whole view begins a page,
                            // and its long texts are cut.
                            let fits = [15, 14, 13, 12, 11, 10, 9, 8]
                                .map(|n| 1 << n)
                                .into_iter()
                                .map(|most| shortened(&shown, most))
                                .find(|cut| size(cut) <= free);
                            shown = fits.unwrap_or_else(|| {
                                // The row can still be named.
                                keep = named + 1;
                                row(json!("The fields of this row are too large to show."))
                            });
                        } else {
                            keep = named;
                            full = true;
                        }
                    }
                    free = free.saturating_sub(size(&shown));
                    out.referents.truncate(keep);
                    let view = out.view.get_or_insert_default();
                    view.field_referents.truncate(keep);
                    if !full {
                        part(&mut out, path.clone(), label);
                        for (pointer, value) in hidden {
                            if let Some(slot) = shown.pointer_mut(&pointer) {
                                *slot = value;
                            }
                        }
                        for (pointer, field) in parts {
                            if shown.pointer(&pointer).is_some() {
                                part(&mut out, format!("{path}{pointer}"), field);
                            }
                        }
                        reading.shown.insert(key);
                        rows.push(shown);
                        kept.push(item.clone());
                    }
                }
                _ => {}
            }
        }
        // Each page reads the rows before it again, and its raw output holds
        // its own rows only.
        if !kept.is_empty() || raw.is_empty() {
            let mut page = json!({"edits":kept});
            for key in ["address", "position", "user_position", "generation"] {
                page[key] = delivery.json[key].clone();
            }
            raw.push(page);
        }
    }
    // A row's own label does not certify that membership is public.
    // With no existence evidence the caller's ceiling still bounds the list.
    out.label = Some(
        labels
            .into_iter()
            .reduce(|a, b| join(&a, &b))
            .unwrap_or_else(|| ceiling.clone()),
    );
    out.sources = vec![SourceRead {
        source: Source::Query {
            address: address.to_string(),
            input: std::mem::take(&mut reading.input),
            position,
            user_position,
            before,
            rows: rows.len() as u64,
            more: full,
        },
        whole: whole && !full,
    }];
    let mut fields = json!({"rows":rows});
    if full {
        reading.follow(&mut out, &mut fields)?;
    }
    out.view.get_or_insert_default().fields = Some(fields);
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
    held: &[Reference],
    generic: bool,
) -> Result<()> {
    match ty {
        Type::Reference(_) | Type::Instance(_) => {
            let pointer = if generic {
                format!("/handles/{}", value.as_u64().ok_or_else(invalid)?)
            } else {
                path.into()
            };
            let r = &held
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
        Type::Optional(t) if !value.is_null() => references(t, value, path, held, generic)?,
        Type::Union(_) if value.is_null() => {}
        Type::Union(_) if ty.beside_null().is_some() => {
            let case = ty.beside_null().ok_or_else(invalid)?;
            references(&case.ty, value, path, held, generic)?;
        }
        Type::Record(fs) | Type::Union(fs) => {
            // The client also accepts a field's ID as its key. A tool's
            // schema has only names, and a skipped field would reach the
            // client with an address that no handle supplied.
            for (name, v) in value.as_object_mut().into_iter().flatten() {
                let f = fs.iter().find(|f| f.name == *name).ok_or_else(invalid)?;
                references(&f.ty, v, &catalog::child(path, name), held, generic)?;
            }
        }
        Type::Array(t) => {
            for (i, v) in value
                .as_array_mut()
                .ok_or_else(invalid)?
                .iter_mut()
                .enumerate()
            {
                references(t, v, &format!("{path}/{i}"), held, generic)?;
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
    if e.kind != ExportKind::Verb
        && !generic
        && let Some(args) = args.as_object_mut()
    {
        args.remove(&catalog::more(&e.parameters));
    }
    let params = Type::Record(e.parameters.clone());
    references(
        e.event.as_ref().unwrap_or(&params),
        &mut args,
        "",
        call.references,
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

/// AGENT-36. The server binds an instance input to the address in its text,
/// so an instance comes from a handle and a literal cannot name one.
pub(super) fn bindings(call: Call<'_>, verb: &str, args: &mut Value) -> Result<()> {
    let named = |v: &Value| {
        v.as_str()
            .and_then(|s| parse_lenient(s, None).ok())
            .is_some_and(|a| a.entity().is_some())
    };
    let handle = |field: &str| -> Result<Value> { Ok(json!(instance(call, field)?.to_string())) };
    let fields = args.as_object_mut().ok_or_else(invalid)?;
    let raw = if verb == "bind" {
        if fields.remove("reference").is_some() {
            let old = fields.insert("binding".into(), handle("reference")?);
            if old.is_some() {
                return Err(client::usage("Pass a binding or a reference").into());
            }
            return Ok(());
        }
        fields.get("binding").is_some_and(named)
    } else {
        let written = fields.remove("bindings");
        let absent = written.is_none();
        let mut literals = match written {
            Some(Value::Object(literals)) => literals,
            None => Map::new(),
            Some(_) => return Err(invalid().into()),
        };
        let raw = literals.values().any(named);
        fields.remove("handles");
        if let Some(links) = fields.remove("references") {
            for (input, index) in links.as_object().ok_or_else(invalid)? {
                let index = index.as_u64().ok_or_else(invalid)?;
                let address = handle(&format!("handles/{index}"))?;
                if literals.insert(input.clone(), address).is_some() {
                    return Err(client::usage("Pass a binding or a reference").into());
                }
            }
        }
        if !absent || !literals.is_empty() {
            fields.insert("bindings".into(), Value::Object(literals));
        }
        raw
    };
    if raw {
        return Err(client::usage("Pass an instance as a reference, not as text").into());
    }
    Ok(())
}

/// The first field of a Home row is the space ID or the profile's
/// address. A profile on another server is outside this deployment.
fn home_space(root: &Address, name: &str, item: Option<client::TypedValue>) -> Option<MlDsa65Did> {
    let client::TypedValue::Record(fields) = item? else {
        return None;
    };
    let Some(client::TypedValue::Text(text)) = fields.get(&0) else {
        return None;
    };
    if name == "spaces" {
        return text.parse().ok();
    }
    let profile = parse_lenient(text, None).ok()?;
    if profile.authority() != root.authority() {
        return None;
    }
    profile.space()?.parse().ok()
}

impl Engine {
    /// SPACE-24. A delegation covering every space has no directory of its
    /// own. Home records the spaces the person created or joined.
    async fn instance_spaces(&mut self) -> Result<Vec<Address>> {
        use commonfabric_core_identity::Covered;
        let mut spaces = vec![space(&self.target)?];
        let mut add = |id: &MlDsa65Did| -> Result<()> {
            let address = Address::new(
                self.target.authority().clone(),
                Some(id.to_string()),
                Some(Entity::SpaceInstance),
                vec![],
            )?;
            if !spaces.contains(&address) {
                spaces.push(address);
            }
            Ok(())
        };
        match &self.scope.spaces {
            Covered::Only(ids) => {
                for id in ids {
                    add(id)?;
                }
            }
            Covered::All => {
                add(&self.issuer)?;
                let home = self.client.requester_home()?;
                let root = client::at(&home, Entity::Root, vec![])?;
                let description = match self.client.describe_labeled(&root).await {
                    Ok(d) => d,
                    Err(e) if readers::not_found(&*e) => return Ok(spaces),
                    Err(e) => return Err(e),
                };
                // The list client returns values without their labels.
                // The session's read bound covers the choice of space.
                self.governed = self.ceiling.clone();
                for name in ["spaces", "profiles"] {
                    if !description.exports.iter().any(|e| {
                        e.name == name
                            && !matches!(e.kind, ExportKind::Query | ExportKind::Verb)
                            && matches!(&e.rows, Some(Type::Record(_)))
                    }) {
                        continue;
                    }
                    let items = self.client.read_list(&export(&root, name)?).await?;
                    for item in items {
                        if let Some(id) = home_space(&root, name, item) {
                            add(&id)?;
                        }
                    }
                }
            }
        }
        Ok(spaces)
    }

    /// Keeps each page in one space so its handles, query position and
    /// membership label all come from the same read.
    pub(super) async fn instances(&mut self, call: Call<'_>) -> Result<ToolOutcome> {
        // Membership and its label can change without a new space plan.
        self.client.clear_cache();
        let spaces = self.instance_spaces().await?;
        let parameters = commonfabric_core_protocol::argument::encode_parameters(&[])
            .ok_or("Invalid instance query")?;
        let page = |base: &Address| {
            Reading::of(
                &[],
                &export(base, "instances")?,
                &parameters,
                "more".into(),
                &Label::default(),
            )
        };
        let mut cursor = call.references.iter().find(|r| r.pointer == "/more");
        let mut result: Option<ToolOutcome> = None;
        for base in &spaces {
            if let Some(previous) = cursor
                && !previous.referent.identity.starts_with(&page(base)?.prefix)
            {
                continue;
            }
            let references = if cursor.take().is_some() {
                call.references
            } else {
                &[]
            };
            let d = match self.client.describe_labeled(base).await {
                Ok(d) => d,
                Err(e) if readers::not_found(&*e) => {
                    self.governed = self.ceiling.clone();
                    continue;
                }
                Err(e) => return Err(e),
            };
            // Even a space without an instances view can decide whether
            // a continuation exists. Without evidence, keep the ceiling.
            let label = catalog::description(&d).unwrap_or_else(|_| self.ceiling.clone());
            self.governed = join(&self.governed, &label);
            let Some(e) = d.exports.iter().find(|e| e.name == "instances") else {
                continue;
            };
            // Offer a continuation only once another list is visible.
            if let Some(mut out) = result {
                let mut fields = out
                    .view
                    .as_mut()
                    .and_then(|v| v.fields.take())
                    .ok_or("Missing rows")?;
                readers::govern(&mut out, &self.governed);
                page(base)?.follow(&mut out, &mut fields)?;
                out.view.get_or_insert_default().fields = Some(fields);
                return Ok(out);
            }
            let mut out = self
                .read(base, e, json!({}), true, Call { references, ..call }, false)
                .await?;
            let fields = out
                .view
                .as_ref()
                .and_then(|v| v.fields.as_ref())
                .ok_or("Missing rows")?;
            if fields.get("more").is_some() {
                readers::govern(&mut out, &self.governed);
                return Ok(out);
            }
            result = Some(out);
        }
        if let Some(mut out) = result {
            readers::govern(&mut out, &self.governed);
            return Ok(out);
        }
        if cursor.is_some() {
            return Err(client::usage("Expected a continuation of this instance listing").into());
        }
        let mut out = events::plain(Disposition::Ok, &self.governed);
        out.view.get_or_insert_default().fields = Some(json!({"rows":[]}));
        Ok(out)
    }

    pub async fn read(
        &mut self,
        base: &Address,
        e: &Export,
        args: Value,
        listing: bool,
        call: Call<'_>,
        generic: bool,
    ) -> Result<ToolOutcome> {
        let address = export(base, &e.name)?;
        let parameters = self.client.parameters(&address, e, &args).await?;
        let more = if generic {
            "more".into()
        } else {
            catalog::more(&e.parameters)
        };
        let mut reading = Reading::of(call.references, &address, &parameters, more, &self.ceiling)?;
        reading.input = args;
        // One extra row tells whether another page follows.
        let count =
            u32::try_from(reading.shown.len() + PAGE_ROWS + 1)?.min(self.client.limits.window);
        let mut after = None;
        let mut seen = BTreeSet::new();
        let mut unshown = 0;
        let mut pages = Vec::new();
        loop {
            let page = self
                .client
                .read_labeled(
                    &address,
                    Read {
                        parameters: parameters.clone(),
                        count: Some(count),
                        after,
                        ..Default::default()
                    },
                )
                .await?;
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
            unshown += placed
                .iter()
                .filter(|(_, id)| !reading.shown.contains(&row_key(id)))
                .count();
            if placed.len() < count as usize || unshown > PAGE_ROWS {
                break;
            }
            let (_, next) = placed.into_iter().max().ok_or("Missing catalog cursor")?;
            if !seen.insert(next) {
                return Err("Repeated catalog cursor".into());
            }
            after = Some(next);
        }
        let mut out = projection(
            &address,
            pages,
            e.rows.as_ref(),
            listing.then_some(self.delegate),
            &self.ceiling,
            reading,
        )?;
        // Ask after the rows arrived, so that a space that was closed while
        // they were read is not taken for an open one.
        let governed = self.space_label(base).await?;
        readers::govern(&mut out, &governed);
        Ok(out)
    }

    pub async fn generic_read(&mut self, call: Call<'_>) -> Result<ToolOutcome> {
        let reference = &call
            .references
            .iter()
            .find(|r| r.pointer == "/target")
            .ok_or_else(invalid)?
            .referent;
        // A handle of any kind passes the loop's check of this position, and
        // what it names need not be an address.
        let addr = parse_lenient(&reference.identity, None).map_err(|_| invalid())?;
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
        let mut out = self.read(&base, e, args, false, call, true).await?;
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
        let out = projection(
            &space,
            vec![page],
            Some(&schema),
            None,
            &Label::default(),
            Reading::default(),
        )
        .unwrap();
        assert_eq!(out.referents[1].shape, "relation/37");
        assert_eq!(out.referents[2].kind, "instance");
    }

    #[test]
    fn a_nullable_argument_takes_null_or_the_plain_value() {
        use commonfabric_core_protocol::describe::Field;
        let field = |id, name: &str, ty| Field {
            id,
            ty,
            name: name.into(),
            label: String::new(),
            optional: false,
        };
        let nullable = |ty| {
            let null = Type::Scalar("null".into());
            Type::Union(vec![field(0, "0", null), field(1, "1", ty)])
        };
        let row = nullable(Type::Reference(5));
        let rows = nullable(Type::Array(Box::new(row.clone())));
        let event = vec![
            field(0, "date", nullable(Type::Scalar("string".into()))),
            field(1, "row", row),
            field(2, "rows", rows),
        ];
        let mut positions = vec![];
        let schema = catalog::record(&event, "", &mut positions, false);
        assert_eq!(
            schema["properties"]["date"],
            json!({"anyOf":[{"type":"null"},{"type":"string"}]})
        );
        let pointers: Vec<_> = positions.iter().map(|p| p.pointer.as_str()).collect();
        assert_eq!(pointers, ["/row", "/rows"]);
        assert!(!catalog::indexed(&Type::Record(event.clone())));

        let held = ["/row", "/rows/1"].map(|pointer| Reference {
            pointer: pointer.into(),
            referent: Referent {
                space: None,
                identity: "held".into(),
                kind: "row".into(),
                shape: "relation/7".into(),
                label: None,
            },
            held: None,
        });
        let event = Type::Record(event);
        let check =
            |mut args: Value| references(&event, &mut args, "", &held, false).map(|()| args);
        let address = json!({"relation":7,"address":"held"});
        assert_eq!(
            check(json!({"date":"2026-01-02","row":"a","rows":[null,"b"]})).unwrap(),
            json!({"date":"2026-01-02","row":address,"rows":[null,address]})
        );
        let empty = json!({"date":null,"row":null,"rows":null});
        assert_eq!(check(empty.clone()).unwrap(), empty);
        assert!(check(json!({"date":null,"row":null,"rows":["a"]})).is_err());
    }

    // AGENT-36. The client reads a field by its name or its ID.
    #[test]
    fn a_field_id_cannot_carry_an_address_past_the_reference_check() {
        use commonfabric_core_protocol::describe::Field;
        let field = |id, name: &str, ty| Field {
            id,
            ty,
            name: name.into(),
            label: String::new(),
            optional: true,
        };
        let shop = Type::Record(vec![field(5, "shop", Type::Instance(7))]);
        let event = Type::Record(vec![field(2, "at", shop)]);
        let held = [Reference {
            pointer: "/handles/0".into(),
            referent: Referent {
                space: None,
                identity: "held".into(),
                kind: "instance".into(),
                shape: "instance".into(),
                label: None,
            },
            held: None,
        }];
        let check = |mut args: Value| references(&event, &mut args, "", &held, true).map(|()| args);
        assert_eq!(
            check(json!({"at":{"shop":0}})).unwrap(),
            json!({"at":{"shop":"held"}})
        );
        for args in [
            json!({"at":{"5":"cf://example.com/other"}}),
            json!({"2":{"shop":"cf://example.com/other"}}),
            json!({"at":{"shop":"cf://example.com/other"}}),
        ] {
            assert!(check(args.clone()).is_err(), "{args}");
        }
    }

    #[test]
    fn tool_6_a_query_read_at_two_positions_states_none_of_them() {
        let mut empty = Writer::payload();
        for word in [0, 1, 7, 0, 0] {
            empty.u32(word).unwrap();
        }
        let empty = empty.finish();
        let step = |position: u64| Delivery {
            changes: decode_projection(&empty, false).unwrap(),
            json: json!({"edits":[], "position":position, "user_position":3}),
        };
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        for (steps, expected) in [(vec![], None), (vec![7, 7], Some(7)), (vec![7, 8], None)] {
            let read = steps.iter().map(|position| step(*position)).collect();
            let none = Label::default();
            let out = projection(&space, read, None, None, &none, Reading::default()).unwrap();
            let Source::Query {
                position,
                user_position,
                ..
            } = &out.sources[0].source
            else {
                panic!("{:?}", out.sources);
            };
            assert_eq!(*position, expected, "{steps:?}");
            assert_eq!(*user_position, (!steps.is_empty()).then_some(3));
        }
    }

    #[test]
    fn t_tool_4_a_page_ends_at_the_bound_and_begins_with_a_larger_row() {
        use commonfabric_core_protocol::{outcome::Value as Data, payload::server};

        let long = "spelt".repeat(VIEW_BYTES as usize / 5 + 1);
        let breads = ["rye", &long, "oat"];
        let list = || {
            let mut w = Writer::payload();
            for word in [0, 1, 7, 0, breads.len() as u32] {
                w.u32(word).unwrap();
            }
            for (id, bread) in (0..).zip(breads) {
                w.byte(2).unwrap();
                w.bytes(&[id; 32]).unwrap();
                w.byte(1).unwrap();
                w.u32(0).unwrap();
                if id == 0 {
                    evidence::encode(&mut w, &client::Label::default()).unwrap();
                }
                w.u32(1).unwrap();
                w.u32(4).unwrap();
                w.bytes(&[1, 0, 1]).unwrap();
                server::values(&mut w, &Data::text(&bread.into()), 0).unwrap();
                w.u32(0).unwrap();
                w.u32(0).unwrap();
            }
            let edits = breads.map(|bread| json!({"op":"update","fields":{"4":bread}}));
            Delivery {
                changes: decode_projection(&w.finish(), false).unwrap(),
                json: json!({"edits":edits}),
            }
        };
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let read = |shown| {
            let reading = Reading {
                prefix: "page:orders:".into(),
                shown,
                more: "more".into(),
                ..Default::default()
            };
            let none = Label::default();
            projection(&space, vec![list()], None, None, &none, reading).unwrap()
        };
        let fields = |out: &ToolOutcome| out.view.clone().unwrap().fields.unwrap();
        // The raw output has whole rows, and no other page's rows.
        let raw = |out: &ToolOutcome, breads: &[&str]| {
            let Some(Content::Inline(raw)) = &out.raw else {
                panic!("{:?}", out.raw);
            };
            let row = |bread: &&str| json!({"op":"update","fields":{"4":bread}});
            let rows: Vec<_> = breads.iter().map(row).collect();
            assert_eq!(raw.as_array().unwrap().len(), 1);
            assert_eq!(raw[0]["edits"], json!(rows));
        };

        let source = |before, rows, more| SourceRead {
            source: Source::Query {
                address: space.to_string(),
                input: Value::Null,
                position: None,
                user_position: None,
                before,
                rows,
                more,
            },
            whole: false,
        };

        let first = read(BTreeSet::new());
        assert_eq!(first.sources, [source(0, 1, true)]);
        assert_eq!(
            fields(&first)["rows"],
            json!([{"row":null,"fields":{"4":"rye"}}])
        );
        raw(&first, &breads[..1]);
        let [row, page] = first.referents.as_slice() else {
            panic!("{:?}", first.referents);
        };
        assert_eq!((row.kind.as_str(), page.kind.as_str()), ("row", PAGE));
        assert_eq!(first.view.unwrap().field_referents[1].pointer, "/more");
        let shown = rows_of(page.identity.strip_prefix("page:orders:").unwrap()).unwrap();
        assert_eq!(shown.len(), 1);

        let last = read(shown);
        assert_eq!(last.sources, [source(1, 2, false)]);
        let fields = fields(&last);
        assert!(fields.to_string().len() < VIEW_BYTES as usize);
        assert!(fields.get("more").is_none());
        assert_eq!(last.referents.len(), 2);
        assert_eq!(fields["rows"][1]["fields"]["4"], "oat");
        let text = fields["rows"][0]["fields"]["4"].as_str().unwrap();
        let (start, cut) = text.split_once('\n').unwrap();
        assert!(long.starts_with(start) && start.len() >= 1 << 14);
        let (some, all) = (start.len(), long.len());
        assert_eq!(
            cut,
            format!("[The text was cut: {some} of its {all} bytes are shown.]")
        );
        raw(&last, &breads[1..]);
    }

    /// Instances that one agent made, one under each of `labels`.
    fn labeled(labels: &[Label]) -> Delivery {
        let mut w = Writer::payload();
        for word in [0, 1, 7, 0, labels.len() as u32] {
            w.u32(word).unwrap();
        }
        let mut named = Vec::new();
        for (i, label) in (0u32..).zip(labels) {
            let mut id = [0; 32];
            id[..4].copy_from_slice(&i.to_be_bytes());
            w.byte(2).unwrap();
            w.bytes(&id).unwrap();
            w.byte(1).unwrap();
            // A label is written once, where it is first named.
            let at = named.iter().position(|l| *l == label);
            w.u32(at.unwrap_or(named.len()) as u32).unwrap();
            if at.is_none() {
                evidence::encode(&mut w, &label.0).unwrap();
                named.push(label);
            }
            w.u32(0).unwrap();
        }
        let agent = json!({"op":"update","fields":{"7":hex::encode([5; 32])}});
        Delivery {
            changes: decode_projection(&w.finish(), false).unwrap(),
            json: json!({"edits":vec![agent; labels.len()]}),
        }
    }

    fn private(seed: u8) -> Label {
        let mut label = Label::default();
        let user = SigningKey::from_seed(&[seed; 32]);
        label
            .0
            .confidentiality
            .push(vec![Atom::User(user.did().to_string())]);
        label
    }

    #[test]
    fn t_tool_20_home_profiles_contribute_only_spaces_on_this_server() {
        use crate::tests::{key, row};
        use client::TypedValue::{Record, Text};
        let home = row(1, 1);
        let other = row(2, 2);
        let id = key(2).did().clone();
        let item = |s: String| Some(Record([(0, Text(s))].into()));
        assert_eq!(
            home_space(&home, "spaces", item(id.to_string())),
            Some(id.clone())
        );
        assert_eq!(
            home_space(&home, "profiles", item(other.to_string())),
            Some(id.clone())
        );
        let foreign = format!("cf://another.example/{id}/~root");
        assert_eq!(home_space(&home, "profiles", item(foreign)), None);
        assert_eq!(home_space(&home, "spaces", item("broken".into())), None);
        assert_eq!(home_space(&home, "spaces", None), None);
        assert_eq!(
            home_space(&home, "spaces", Some(Record(Default::default()))),
            None
        );
    }

    #[test]
    fn t_tool_4_a_page_carries_the_labels_of_rows_it_does_not_show() {
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let read = |labels: &[Label], reading| {
            let agent = Some([5; 32]);
            let ceiling = Label::default();
            projection(
                &space,
                vec![labeled(labels)],
                None,
                agent,
                &ceiling,
                reading,
            )
            .unwrap()
        };
        let more = |out: &ToolOutcome| {
            let fields = out.view.as_ref().unwrap().fields.as_ref().unwrap();
            fields.get("more").is_some()
        };
        let begin = |references: &[Reference], parameters: &[u8]| {
            let more = "more".to_string();
            Reading::of(references, &space, parameters, more, &Label::default())
        };
        // One label of its own on the first row, and one on the row that
        // tells whether rows follow.
        let mut labels = vec![Label::default(); PAGE_ROWS + 1];
        labels[0] = private(1);
        labels[PAGE_ROWS] = private(2);
        let first = read(&labels, begin(&[], b"open").unwrap());
        assert!(more(&first));
        assert_eq!(first.label, Some(join(&private(1), &private(2))));

        // A handle's label is the outcome's. The next page depends on it,
        // whatever the rows that were shown have become.
        let mut referent = first.referents.last().unwrap().clone();
        assert_eq!((referent.kind.as_str(), &referent.label), (PAGE, &None));
        referent.label = first.label.clone();
        let held = [Reference {
            pointer: "/more".into(),
            referent,
            held: None,
        }];
        labels.fill(Label::default());
        let last = read(&labels, begin(&held, b"open").unwrap());
        assert!(!more(&last));
        assert_eq!(last.referents.len(), 1);
        assert_eq!(last.label, first.label);

        // Of a row that a later page does not show again, too.
        labels[1] = private(4);
        let last = read(&labels, begin(&held, b"open").unwrap());
        let all = join(first.label.as_ref().unwrap(), &private(4));
        assert_eq!(last.label, Some(all));

        assert!(begin(&held, b"finished").is_err());
    }

    /// A failed value is distinct from a value that the row does not have.
    #[test]
    fn a_row_names_its_values_that_failed() {
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let ceiling = Label::default();
        let mut page = labeled(&[ceiling.clone(), ceiling.clone()]);
        page.json["edits"][1]["unavailable"] = json!({"9":"error"});
        let out = projection(&space, vec![page], None, None, &ceiling, Reading::default());
        let rows = &out.unwrap().view.unwrap().fields.unwrap()["rows"];
        assert_eq!(rows[0].get("unavailable"), None);
        assert_eq!(rows[1]["unavailable"], json!({"9":"error"}));
    }

    #[test]
    fn t_tool_17_20_the_creator_mark_keeps_the_delegate_label() {
        use commonfabric_core_protocol::{outcome::Value as Data, payload::server};

        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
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
        let out = projection(
            &space,
            vec![page],
            None,
            Some([5; 32]),
            &Label::default(),
            Reading::default(),
        )
        .unwrap();
        assert_eq!(out.referents[0].label.as_ref(), Some(&row));
        assert_eq!(
            out.view.unwrap().fields.unwrap()["rows"][0]["fields"]["made_by_agent"],
            false
        );
        assert!(out.parts.iter().any(|p| p.at
            == PartPlace::Field("/rows/0/fields/made_by_agent".into())
            && out.labels[p.label as usize] == delegate));
    }

    #[test]
    fn t_tool_4_a_private_field_has_no_effect_on_the_count_or_the_row_label() {
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let mut page = labeled(&[Label::default(), Label::default()]);
        let edit = page.changes.values_mut().flatten().next().unwrap();
        let Edit::Update { fields, .. } = edit else {
            unreachable!()
        };
        let note = private(2);
        fields.insert(
            9,
            Some(client::Field {
                wrapped: false,
                reason: None,
                value: None,
                labels: vec![note.0.clone()],
                references: Default::default(),
            }),
        );
        let text = "a".repeat(VIEW_BYTES as usize * 2);
        page.json["edits"][0]["fields"]["9"] = json!(text);
        let out = projection(
            &space,
            vec![page],
            None,
            None,
            &Label::default(),
            Reading::default(),
        )
        .unwrap();
        assert_eq!(out.label, Some(Label::default()));
        assert_eq!(out.parts.len(), 3);
        assert_eq!(
            out.parts[1].at,
            harness_records::PartPlace::Field("/rows/0/fields/9".into())
        );
        assert_eq!(&out.labels[out.parts[1].label as usize], &note);
        assert_eq!(out.referents[0].label, Some(Label::default()));
        let fields = out.view.unwrap().fields.unwrap();
        assert_eq!(fields["rows"].as_array().unwrap().len(), 2);
        assert_eq!(fields["rows"][0]["fields"]["9"], text);
    }

    #[test]
    fn t_tool_4_the_size_of_a_held_row_does_not_change_the_page() {
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let mut page = labeled(&[Label::default(), private(1), Label::default()]);
        let note = "a".repeat(VIEW_BYTES as usize * 2);
        page.json["edits"][1]["fields"]["7"] = json!(note);
        let out = projection(
            &space,
            vec![page],
            None,
            None,
            &Label::default(),
            Reading::default(),
        )
        .unwrap();
        let fields = out.view.unwrap().fields.unwrap();
        assert_eq!(fields["rows"].as_array().unwrap().len(), 3);
        assert_eq!(fields["rows"][1]["fields"]["7"], note);
        assert!(fields.get("more").is_none());
    }

    #[test]
    fn a_nonempty_page_without_membership_evidence_keeps_the_ceiling() {
        let owner = SigningKey::from_seed(&[3; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let ceiling = private(1);
        let out = projection(
            &space,
            vec![labeled(&[Label::default()])],
            None,
            None,
            &ceiling,
            Reading::default(),
        )
        .unwrap();
        assert_eq!(out.label, Some(ceiling));
    }

    #[test]
    fn t_tool_4_a_read_labels_each_row_separately() {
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
        let out = projection(
            &space,
            vec![page],
            None,
            None,
            &Label::default(),
            Reading::default(),
        )
        .unwrap();
        assert_eq!(out.label, Some(Label::default()));
        assert_eq!(out.labels, labels);
        assert_eq!(out.parts.len(), 2);
        for (i, part) in out.parts.iter().enumerate() {
            assert_eq!(
                part.at,
                harness_records::PartPlace::Field(format!("/rows/{i}"))
            );
            assert_eq!(part.label, i as u32);
        }
        assert_eq!(out.referents.len(), 2);
        for (r, label) in out.referents.iter().zip(labels) {
            assert_eq!(r.label, Some(label));
        }
    }
}
