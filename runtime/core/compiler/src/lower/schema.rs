//! Splits scoped singletons from collections and retains the type checker's
//! resolved policy atoms, including separate read floors and write ceilings.
use super::*;

#[derive(Clone)]
pub(super) struct Row {
    pub(super) path: String,
    pub(super) scope: Scope,
    pub(super) fields: Fields,
    pub(super) collection: Option<Field>,
    pub(super) input: Option<String>,
    /// The path of the declaration that gives a collection its read floor.
    floor: String,
    /// Whether the input declares a read floor itself, for the collection of
    /// another pattern.
    input_floor: bool,
    pub(super) key: Option<Key>,
}

pub(super) fn attribute<'a>(field: &'a Field, name: &str) -> Option<&'a Ty> {
    field.attributes.iter().find(|(n, _)| n == name)?.1.as_ref()
}

fn policy_error(message: &str) -> Error {
    Error::error("", "PLAN-50", message)
}

pub(super) fn default_literal(ty: &TypeDef, value: &Ty) -> Result<Literal> {
    Ok(match value {
        Ty::Numeric(n) => Literal::Number {
            value: Number::new(
                n.parse()
                    .map_err(|_| policy_error("invalid numeric default"))?,
            ),
        },
        Ty::Literal(s) => {
            if let TypeDef::Enum { cases } = ty {
                Literal::Enum {
                    tag: cases
                        .iter()
                        .find(|(_, name)| *name == s)
                        .map(|(&tag, _)| tag)
                        .ok_or_else(|| policy_error("invalid enum default"))?,
                }
            } else {
                Literal::String { value: s.clone() }
            }
        }
        Ty::Boolean(value) => Literal::Bool { value: *value },
        Ty::Tuple(items) if items.is_empty() && matches!(ty, TypeDef::Array { .. }) => {
            Literal::Array { elements: vec![] }
        }
        _ => return Err(policy_error("unsupported default")),
    })
}

pub(super) fn policy_path(lock: Option<&PlanLock>, path: &str, role: &str) -> String {
    let name = format!("{path}:{role}");
    // An existing UI reservation cannot establish that its condition
    // belongs to the handler. Keep it independent on recompilation.
    if role == "pairedContract"
        && let Some(lock) = lock
    {
        let independent = format!("{path}:uiContract");
        if !lock.policies.active.contains_key(&name)
            && lock.policies.active.contains_key(&independent)
        {
            return independent;
        }
    }
    if role == "Confidential" && !lock.is_some_and(|l| l.policies.active.contains_key(&name)) {
        format!("{path}:floor")
    } else {
        name
    }
}

/// The path of an output's policy beside a stored field of the same name.
pub(super) fn own_output_path(path: &str) -> String {
    format!("output:{path}")
}

/// Returns the path under which the lock names an output's policy.
pub(super) fn output_path(lock: Option<&PlanLock>, path: &str, role: &str) -> String {
    let own = own_output_path(path);
    if lock.is_some_and(|l| {
        l.policies
            .active
            .contains_key(&policy_path(Some(l), &own, role))
    }) {
        own
    } else {
        path.into()
    }
}

pub(super) fn write_attribute(role: &str) -> bool {
    matches!(
        role,
        "WriteAuthorizedBy" | "uiContract" | "pairedContract" | "ownerPrincipal" | "AddIntegrity"
    )
}

pub(super) fn declare_policies(path: &str, f: &Field, d: &mut Declarations) -> Result<()> {
    let mut seen = Set::new();
    for (role, _) in &f.attributes {
        // A field can have only one mandatory gesture condition.
        let n = if role == "pairedContract" {
            "uiContract"
        } else {
            role.as_str()
        };
        // Both wrappers declare the field's one authorship claim.
        let slot = if n == "AuthoredForCurrentUser" {
            "AuthoredByCurrentUser"
        } else {
            n
        };
        if !seen.insert(slot) {
            return Err(policy_error("duplicate field wrapper"));
        }
        match n {
            "Confidential" | "MaxConfidentiality" => d.policies.push(format!("{path}:{n}")),
            "WriteAuthorizedBy" => d.policies.push(format!("{path}:authorizedWriters")),
            "AuthoredByCurrentUser" | "AuthoredForCurrentUser" => {
                d.policies.push(format!("{path}:authorship"))
            }
            "RepresentsCurrentUser" => d.policies.push(format!("{path}:representedPrincipal")),
            "RequiresIntegrity" => d.policies.push(format!("{path}:requirement")),
            "uiContract" | "ownerPrincipal" | "AddIntegrity" => {
                d.policies.push(format!("{path}:{role}"))
            }
            "AllowListingSkip" | "Wish" | "Default" | "PerSpace" | "PerUser" | "PerSession"
            | "Presence" => {}
            _ => {
                return Err(policy_error(&crate::advice::unsupported(n, path)));
            }
        }
    }
    Ok(())
}

fn declare_row_policies(path: &str, f: &Field, d: &mut Declarations) -> Result<()> {
    if attribute(f, "uiContract").is_some()
        && matches!(attribute(f, "WriteAuthorizedBy"), Some(Ty::Writer(_)))
    {
        return Err(policy_error(&format!(
            "an independent UI condition needs a singleton target on {path}. Use TrustedActionWrite to pair the row writer with its action"
        )));
    }
    declare_policies(path, row_policy(f).as_ref().unwrap_or(f), d)
}

/// A collection field has no singleton target for a named review. Keep its
/// handler and gesture together, as for a writer inside WritePolicyAnyOf.
fn row_policy(f: &Field) -> Option<Field> {
    let Ty::Writer(key) = attribute(f, "WriteAuthorizedBy")? else {
        return None;
    };
    let contract = attribute(f, "pairedContract")?;
    // Leave duplicates for declare_policies to reject.
    if f.attributes
        .iter()
        .filter(|(name, _)| matches!(name.as_str(), "uiContract" | "pairedContract"))
        .count()
        != 1
    {
        return None;
    }
    let mut field = f.clone();
    field
        .attributes
        .retain(|(name, _)| name != "pairedContract");
    let (_, writer) = field
        .attributes
        .iter_mut()
        .find(|(name, _)| name == "WriteAuthorizedBy")?;
    *writer = Some(Ty::ReviewedWriter(key.clone(), contract.clone().into()));
    Some(field)
}

/// A child that receives a row must resolve it with the owner's permanent
/// relation and field IDs. A second owner makes that choice ambiguous, and
/// its path is kept to name both.
#[derive(Default)]
pub(super) struct Owners(Map<Key, (Row, Option<String>)>);

impl Owners {
    /// Propagates the exact storage shape down application edges only.
    pub fn inherit(&mut self, rows: &[Row]) {
        for row in rows {
            if let Some(key) = &row.key {
                self.0
                    .entry(key.clone())
                    .and_modify(|(first, second)| {
                        if first.path != row.path {
                            second.get_or_insert_with(|| row.path.clone());
                        }
                    })
                    .or_insert_with(|| {
                        let mut shared = row.clone();
                        shared.input = None;
                        (shared, None)
                    });
            }
        }
    }

    fn provider(&self, key: &Key) -> std::result::Result<Option<Row>, String> {
        match self.0.get(key) {
            None => Ok(None),
            Some((row, None)) => Ok(Some(row.clone())),
            Some((first, Some(second))) => {
                let name = |path: &str| path.rsplit('.').next().unwrap_or(path).to_owned();
                Err(format!(
                    "ambiguous row provider: `{}` and `{}` hold rows of the same type, and an instance created here takes rows of that type. Give one of the two lists an `interface` of its own",
                    name(&first.path),
                    name(second),
                ))
            }
        }
    }
}

/// A handler's reference type includes the complete row and the durable
/// field ID of the supplying pattern. Retain that schema for its consumers.
#[derive(Default)]
pub(super) struct Providers {
    rows: Map<RelationId, Row>,
    fields: Map<InputId, (RelationId, FieldId)>,
}

impl Providers {
    pub fn forward(&mut self, input: InputId, slot: &Slot) -> Result<()> {
        let field = slot
            .field
            .ok_or_else(|| policy_error("expected a singleton field"))?;
        let source = (slot.relation, field);
        if self
            .fields
            .insert(input, source)
            .is_some_and(|prior| prior != source)
        {
            return Err(policy_error("ambiguous writable field provider"));
        }
        Ok(())
    }
}

pub(super) fn wish(f: &Field) -> Option<WishSpec> {
    let Ty::Tuple(pair) = attribute(f, "Wish")? else {
        return None;
    };
    let [Ty::Literal(from), Ty::Literal(name)] = pair.as_slice() else {
        return None;
    };
    let source = if from.index_key() == stringify!(home).as_bytes() {
        WishSource::Home
    } else {
        WishSource::Space
    };
    Some(WishSpec {
        source,
        name: name.clone(),
    })
}

/// Another instance offers the list that a wish finds. Its records are values,
/// also in a pattern that stores rows of the same `interface`. What a field of
/// that `interface` says about its storage is for those rows: a value that is
/// offered brings its own label.
fn offered_list(f: &Field) -> std::result::Result<Field, String> {
    let mut field = f.clone();
    let list = match &f.ty {
        Ty::Optional(t) => t.as_ref(),
        t => t,
    };
    if wish(f).is_some()
        && matches!(list, Ty::Array(element, _) if !matches!(**element, Ty::Instance(_)))
    {
        let requires = |f: &Field| {
            f.attributes
                .iter()
                .any(|(name, _)| name == "RequiresIntegrity")
        };
        let mut required = false;
        field.ty = crate::types::plain(&f.ty, &mut |f| {
            required |= requires(f);
            f.attributes.clear();
        });
        // Each field of an offered record has a label of its own. A check of
        // the record would not see them.
        if required || requires(f) && list.item().is_some_and(|item| item.fields().is_some()) {
            return Err("a wished list of records cannot require integrity".into());
        }
    }
    Ok(field)
}

/// Whether the input wishes for a list of records.
fn wishes_records(f: &Field) -> bool {
    let list = match &f.ty {
        Ty::Optional(t) => t.as_ref(),
        t => t,
    };
    wish(f).is_some()
        && matches!(list, Ty::Array(element, _)
            if !matches!(**element, Ty::Instance(_)) && element.fields().is_some())
}

fn attribute_present(f: &Field) -> bool {
    f.attributes.iter().any(|(name, _)| name == "Presence")
}

/// The interface whose stored row an input refers to. A wish, a presence value
/// and an input that allows `null` hold the record itself.
pub(super) fn referenced_row(f: &Field) -> Option<&Key> {
    let ty = match &f.ty {
        Ty::Optional(t) => t.as_ref(),
        t => t,
    };
    match ty {
        Ty::Row(key, _) if wish(f).is_none() && !attribute_present(f) => Some(key),
        _ => None,
    }
}

// An optional writable input still binds its backing column. Only the
// column can be absent. Its value is not another writable reference.
fn writable_input(ty: &Ty) -> Option<&Ty> {
    let inner = match ty {
        Ty::Optional(t) => t.as_ref(),
        other => other,
    };
    match inner {
        Ty::Writable(t) => Some(t),
        _ => None,
    }
}

pub(super) fn scope(f: &Field) -> std::result::Result<Scope, String> {
    let mut scope = None;
    for (n, _) in &f.attributes {
        let s = match n.as_str() {
            "PerSpace" => Scope::PerSpace,
            "PerUser" => Scope::PerUser,
            "Presence" | "PerSession" => Scope::PerSession,
            _ => continue,
        };
        if scope.replace(s).is_some() {
            return Err("multiple scopes".into());
        }
    }
    if wish(f).is_some_and(|w| w.source == WishSource::Home) {
        if scope.is_some() {
            return Err("a home wish takes no scope".into());
        }
        return Ok(Scope::PerUser);
    }
    Ok(scope.unwrap_or(Scope::PerSpace))
}

/// Adds the interfaces of all records in the type of a value.
fn named_records(ty: &Ty, found: &mut Set<Key>) {
    match ty {
        Ty::Row(key, fields) => {
            if found.insert(key.clone()) {
                fields.values().for_each(|f| named_records(&f.ty, found));
            }
        }
        Ty::Record(fields) => fields.values().for_each(|f| named_records(&f.ty, found)),
        Ty::Array(t, _) | Ty::Optional(t) | Ty::Nullable(t) => named_records(t, found),
        Ty::Tuple(ts) | Ty::Union(ts) => ts.iter().for_each(|t| named_records(t, found)),
        _ => {}
    }
}

/// Lists the rows that the pattern `root` stores or takes from its callers.
/// `given` names the inputs that some caller in the program gives.
pub(super) fn inventory(
    owners: &Owners,
    root: &str,
    state: &Fields,
    d: &mut Declarations,
    given: &Set<String>,
    needs_owner: bool,
) -> std::result::Result<Vec<Row>, String> {
    let mut rows = Map::new();
    let mut borrowed = Set::new();
    for (name, f) in state {
        let path = format!("{root}.{name}");
        let scope = scope(f).map_err(|e| format!("{e} on {name}"))?;
        declare_policies(&path, f, d).map_err(|e| e.message)?;
        d.exports.push(format!("input:{path}"));
        // A wished record with verbs describes the provider's interface.
        // Store its handle and keep the verbs in the contract.
        let mut contract;
        let payload = match &f.ty {
            Ty::Optional(t) => t.as_ref(),
            t => t,
        };
        let f = if wish(f).is_some()
            && matches!(payload, Ty::Row(..) | Ty::Record(_))
            && payload
                .fields()
                .is_some_and(|fields| fields.values().any(|field| matches!(field.ty, Ty::Verb(_))))
        {
            contract = f.clone();
            let instance = Ty::Instance(payload.clone().into());
            contract.ty = if matches!(f.ty, Ty::Optional(_)) {
                Ty::Optional(instance.into())
            } else {
                instance
            };
            &contract
        } else {
            f
        };
        interface::declare(&f.ty, d).map_err(|e| e.message)?;
        if let Ty::Instance(t) = &f.ty {
            for (field, def) in t.fields().into_iter().flatten() {
                if !matches!(def.ty, Ty::Verb(_) | Ty::View) {
                    d.exports.push(format!("member:{path}.{field}"));
                }
            }
        }
        if let Ty::Array(element, _) = &f.ty
            && wish(f).is_none()
            && !matches!(element.as_ref(), Ty::Instance(_))
            && let Some(fields) = element.fields()
        {
            if let Ty::Row(key, _) = element.as_ref()
                && !f.default
                && let Some(mut provider) = owners.provider(key)?
            {
                let Some(source) = &provider.collection else {
                    return Err("expected a collection provider".into());
                };
                if provider.fields != *fields
                    || f.attributes.iter().any(|a| {
                        !(source.attributes.contains(a)
                            || a.0 == "Confidential" && source.attributes.is_empty())
                    })
                {
                    return Err(format!(
                        "The list supplied for `{name}` has different fields or policies. Give \
                         this input the same row type and declarations as the supplied list."
                    ));
                }
                if source.attributes.is_empty() && !f.attributes.is_empty() {
                    provider.collection = Some(f.clone());
                    provider.floor.clone_from(&path);
                }
                provider.input = Some(name.clone());
                provider.input_floor = attribute(f, "Confidential").is_some();
                borrowed.insert(provider.path.clone());
                if rows.insert(provider.path.clone(), provider).is_some() {
                    return Err("ambiguous collection input".into());
                }
                continue;
            }
            if f.attributes.iter().any(|(name, _)| {
                matches!(
                    name.as_str(),
                    "AuthoredByCurrentUser"
                        | "AuthoredForCurrentUser"
                        | "RepresentsCurrentUser"
                        | "RequiresIntegrity"
                        | "AddIntegrity"
                )
            }) {
                return Err(format!("apply integrity to the fields of {path}"));
            }
            for (key, field) in fields {
                if field.attributes.iter().any(|(n, _)| n.starts_with("Per"))
                    && scope != Scope::PerSpace
                {
                    return Err(format!("unsupported nested scope on {key}"));
                }
                declare_row_policies(&format!("{path}.{key}"), field, d).map_err(|e| e.message)?;
            }
            rows.insert(
                path.clone(),
                Row {
                    floor: path.clone(),
                    path,
                    scope,
                    fields: fields.clone(),
                    key: if let Ty::Row(key, _) = &**element {
                        Some(key.clone())
                    } else {
                        None
                    },
                    collection: Some(f.clone()),
                    input: Some(name.clone()),
                    input_floor: false,
                },
            );
        } else {
            d.exports.push(format!("state:{path}"));
            let key = if attribute_present(f) {
                d.handlers.push(format!("presence:{root}/Presence.{name}"));
                format!("{root}/Presence")
            } else {
                format!("{root}/{scope:?}")
            };
            rows.entry(key.clone())
                .or_insert_with(|| Row {
                    floor: key.clone(),
                    path: key,
                    scope,
                    fields: Map::new(),
                    collection: None,
                    input: None,
                    input_floor: false,
                    key: None,
                })
                .fields
                .insert(name.clone(), offered_list(f)?);
        }
    }
    // The host seeds a singleton for each bound relation. A provider with
    // constant inputs still needs one owner for its per-row instance handle.
    if needs_owner {
        let path = format!("{root}/PerSpace");
        rows.entry(path.clone()).or_insert_with(|| {
            let name = "[instanceOwner]";
            d.exports.push(format!("input:{root}.{name}"));
            d.exports.push(format!("state:{root}.{name}"));
            let mut owner = Field::new(Ty::Bool);
            owner
                .attributes
                .push(("Default".into(), Some(Ty::Boolean(true))));
            Row {
                floor: path.clone(),
                path,
                scope: Scope::PerSpace,
                fields: Map::from([(name.into(), owner)]),
                collection: None,
                input: None,
                input_floor: false,
                key: None,
            }
        });
    }
    // A reference shares the relation of its collection even when the
    // referring field comes first. A standalone row owns a separate scope.
    let mut known = rows
        .values()
        .filter_map(|row| row.key.clone())
        .collect::<Set<_>>();
    // A named record used only inside another row (for example an audit
    // payload) is inline. Collections and standalone bindings establish
    // identity. References to them share a single durable type.
    let standalone = state
        .values()
        .filter_map(referenced_row)
        .cloned()
        .collect::<Set<_>>();
    let mut taken = Set::new();
    for (_, field) in state.iter().filter(|(name, _)| given.contains(*name)) {
        named_records(&field.ty, &mut taken);
    }

    let mut pending = rows
        .keys()
        .cloned()
        .collect::<std::collections::VecDeque<_>>();
    while let Some(path) = pending.pop_front() {
        let mut nested = vec![];
        let row = &rows[&path];
        for (name, f) in &row.fields {
            let ty = match &f.ty {
                Ty::Optional(t) => &**t,
                t => t,
            };
            let Ty::Row(key, fields) = ty else { continue };
            // References inside a borrowed row keep the supplying relation's
            // identity even when the child receives only the outer row.
            if known.contains(key) || !(standalone.contains(key) || borrowed.contains(&path)) {
                continue;
            }
            if let Some(owner) = owners.provider(key)? {
                known.insert(key.clone());
                borrowed.insert(owner.path.clone());
                nested.push(owner);
                continue;
            }
            // An input that a caller gives takes the caller's value, and that
            // is a record where no caller has rows of this type. An input that
            // no caller gives, as in the installed pattern, has a row here.
            // An interface has one form in a pattern, so a record of it inside
            // another given input counts too.
            if !standalone.contains(key) || taken.contains(key) {
                continue;
            }
            known.insert(key.clone());
            let parent = if row.key.is_some() || row.collection.is_some() {
                &path
            } else {
                root
            };
            let path = format!("{parent}.{name}/row");
            for (n, field) in fields.iter() {
                if field.attributes.iter().any(|(n, _)| n.starts_with("Per")) {
                    return Err(format!("unsupported nested scope on {n}"));
                }
                declare_row_policies(&format!("{path}.{n}"), field, d).map_err(|e| e.message)?;
            }
            nested.push(Row {
                floor: path.clone(),
                path,
                scope: row.scope,
                fields: (**fields).clone(),
                collection: None,
                input: None,
                input_floor: false,
                key: Some(key.clone()),
            });
        }
        for row in nested {
            pending.push_back(row.path.clone());
            rows.insert(row.path.clone(), row);
        }
    }
    for row in rows.values() {
        if borrowed.contains(&row.path) {
            continue;
        }
        d.relations
            .push((row.path.clone(), row.fields.keys().cloned().collect()))
    }
    Ok(rows.into_values().collect())
}

fn atom(t: &Ty, inputs: &Map<String, InputId>) -> Option<PolicyAtom> {
    let fields = t.policy_fields()?;
    let Ty::Literal(name) = &fields.get("type")?.ty else {
        return None;
    };
    if name.index_key() == b"https://commonfabric.org/cfc/atom/Caveat" && fields.len() == 3 {
        let Ty::Literal(kind) = &fields.get("kind")?.ty else {
            return None;
        };
        let Ty::Literal(source) = &fields.get("source")?.ty else {
            return None;
        };
        let source: commonfabric_core_ir::identity::Id =
            std::str::from_utf8(source.index_key()).ok()?.parse().ok()?;
        use commonfabric_core_kernel::Atom;
        let Atom::Caveat { kind, source } = Atom::caveat(
            std::str::from_utf8(kind.index_key()).ok()?,
            *source.as_bytes(),
        )?
        else {
            return None;
        };
        return Some(PolicyAtom {
            kind: atom_kind::CAVEAT,
            parameters: vec![
                AtomParameter::Text {
                    value: kind.as_str().into(),
                },
                AtomParameter::Digest { bytes: source },
            ],
            guards: Default::default(),
            evidence: Default::default(),
        });
    }
    if fields.len() != 2 {
        return None;
    }
    let kind = match std::str::from_utf8(name.index_key())
        .ok()?
        .strip_prefix("https://commonfabric.org/cfc/atom/")?
    {
        "User" => atom_kind::USER,
        "Service" => atom_kind::SERVICE,
        "DisplayableToUser" => atom_kind::DISPLAYABLE_TO_USER,
        _ => return None,
    };
    let arg = match &fields.get("subject")?.ty {
        Ty::Literal(s) if !s.index_key().is_empty() => {
            AtomParameter::Principal { value: s.clone() }
        }
        subject if kind == atom_kind::USER && subject.policy_fields().is_some() => {
            let fields = subject.policy_fields()?;
            if fields.len() != 1 {
                return None;
            }
            let Ty::Literal(name) = &fields.get("input")?.ty else {
                return None;
            };
            let name = String::from_utf16(&name.to_utf16()).ok()?;
            AtomParameter::Input {
                input: *inputs.get(&name)?,
            }
        }
        Ty::CurrentPrincipal => AtomParameter::Context {
            value: ContextValue::Principal,
        },
        _ => return None,
    };
    Some(PolicyAtom {
        kind,
        parameters: vec![arg],
        guards: Default::default(),
        evidence: Default::default(),
    })
}

/// Keeps each authored disjunction intact. A missing binding makes the
/// declaration unresolved even if other alternatives have fixed labels.
fn policy_clauses(
    value: &Ty,
    mut resolve: impl FnMut(&Ty) -> Result<Option<PolicyAtom>>,
) -> Result<Option<PlanKeys<PolicyClause>>> {
    let Ty::Tuple(items) = value else {
        return Ok(None);
    };
    let mut clauses = PlanKeys::new();
    for item in items.iter() {
        let terms = match item {
            Ty::AnyOf(items) => items.as_slice(),
            term => std::slice::from_ref(term),
        };
        let mut alternatives = PlanKeys::new();
        for term in terms {
            let Some(resolved) = resolve(term)? else {
                return Ok(None);
            };
            if resolved.kind == atom_kind::CAVEAT && matches!(item, Ty::AnyOf(_)) {
                return Err(policy_error(
                    "a caveat needs its own confidentiality clause",
                ));
            }
            alternatives.insert(resolved);
        }
        clauses.insert(PolicyClause { alternatives });
    }
    Ok(Some(clauses))
}

/// Charge the portable and kernel copies before building either. Defer
/// inputs, policies defined in modules and the current principal.
fn fixed_atom(
    term: &Ty,
    budget: &mut crate::limits::Budget,
    entry: &str,
) -> Result<Option<PolicyAtom>> {
    let (Ty::Record(fields) | Ty::Row(_, fields)) = term else {
        return Ok(None);
    };
    if !matches!(fields.len(), 2 | 3) {
        return Ok(None);
    }
    budget.charge(entry, 64 * fields.len())?;
    for field in fields.values() {
        let Ty::Literal(text) = &field.ty else {
            return Ok(None);
        };
        budget.charge(entry, text.index_key().len() * 2)?;
    }
    Ok(atom(term, &Map::new()))
}

impl Field {
    /// Projects a scalar field's read floor or write ceiling (PLAN-87).
    /// Reading a field with a variable label retains the known floor.
    pub(crate) fn declared_label(
        &self,
        write: bool,
        budget: &mut crate::limits::Budget,
        entry: &str,
    ) -> Result<flow::DeclaredLabel> {
        use flow::DeclaredLabel;

        budget.charge(entry, 1 + self.attributes.len() * 16)?;
        let mut policy = empty_policy();
        let mut runtime = false;
        let mut seen = Set::new();
        for (name, value) in &self.attributes {
            if !seen.insert(name) {
                return Ok(DeclaredLabel::RUNTIME);
            }
            match name.as_str() {
                "Default" | "PerSpace" | "PerSession" | "PerUser" => continue,
                "MaxConfidentiality" if !write => {
                    runtime = true;
                    continue;
                }
                "Confidential" | "MaxConfidentiality" => {}
                _ => return Ok(DeclaredLabel::RUNTIME),
            }
            let Some(value) = value else {
                return Ok(DeclaredLabel::RUNTIME);
            };
            let Some(clauses) = policy_clauses(value, |term| fixed_atom(term, budget, entry))?
            else {
                return Ok(DeclaredLabel::RUNTIME);
            };
            policy.confidentiality.clauses.extend(clauses);
        }
        Ok(DeclaredLabel::from_policy(&policy, runtime))
    }
}

/// Whether the field requires a claim that belongs to one value, such as its
/// author. Only a certificate passes from several values to a computed one.
pub(super) fn requires_own_claim(field: &Field) -> bool {
    let claims = match attribute(field, "RequiresIntegrity") {
        Some(Ty::Tuple(claims)) => claims.as_slice(),
        Some(claim) => std::slice::from_ref(claim),
        None => &[],
    };
    claims.iter().any(|claim| certification(claim).is_none())
}

/// String IDs and the structured PolicyCertified form denote the same witness.
fn certification(item: &Ty) -> Option<AtomParameter> {
    let policy = match item {
        Ty::Literal(value) => value,
        _ => {
            let fields = item.policy_fields()?;
            if fields.len() != 2
                || !matches!(&fields.get("type")?.ty, Ty::Literal(t) if t.index_key() == b"https://commonfabric.org/cfc/atom/PolicyCertified")
            {
                return None;
            }
            let Ty::Literal(value) = &fields.get("policy")?.ty else {
                return None;
            };
            value
        }
    };
    let parameter = AtomParameter::Text {
        value: policy.clone(),
    };
    parameter.nonempty_text()?;
    Some(parameter)
}

fn write_condition(role: &str, value: &Ty) -> Option<PolicyAtom> {
    let tuple = |value: &Ty| {
        let Ty::Tuple(items) = value else { return None };
        Some(AtomParameter::Tuple {
            values: items
                .iter()
                .map(|item| certification(item).map(AtomParameter::certified))
                .collect::<Option<_>>()?,
        })
    };
    let (kind, parameters) = match role {
        "ownerPrincipal" => (
            atom_kind::OWNER_PRINCIPAL,
            vec![match value {
                Ty::CurrentPrincipal => AtomParameter::Context {
                    value: ContextValue::Principal,
                },
                Ty::Literal(value) => AtomParameter::Principal {
                    value: value.clone(),
                },
                _ => return None,
            }],
        ),
        "uiContract" => {
            let fields = value.policy_fields()?;
            (
                atom_kind::UI_ACTION,
                vec![
                    certification(&fields.get("action")?.ty)?,
                    certification(&fields.get("trustedPattern")?.ty)?,
                    tuple(&fields.get("requiredEventIntegrity")?.ty)?,
                ],
            )
        }
        "AddIntegrity" => (atom_kind::ADD_INTEGRITY, vec![tuple(value)?]),
        _ => return None,
    };
    Some(PolicyAtom {
        kind,
        parameters,
        guards: Default::default(),
        evidence: Default::default(),
    })
}

pub(super) fn empty_policy() -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

/// Keeps the connective only when its arity affects the requirement.
fn canonical_integrity(expr: IntegrityExpr) -> IntegrityExpr {
    match expr {
        IntegrityExpr::All { mut terms } | IntegrityExpr::Any { mut terms } if terms.len() == 1 => {
            canonical_integrity(terms.pop().unwrap())
        }
        IntegrityExpr::All { terms } => IntegrityExpr::All {
            terms: terms.into_iter().map(canonical_integrity).collect(),
        },
        IntegrityExpr::Any { terms } => IntegrityExpr::Any {
            terms: terms.into_iter().map(canonical_integrity).collect(),
        },
        leaf => leaf,
    }
}

fn current_principal(kind: u32) -> PolicyAtom {
    PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Context {
            value: ContextValue::Principal,
        }],
        guards: Default::default(),
        evidence: Default::default(),
    }
}

// This policy depends only on the viewing principal, which is shared by a
// mounted child and its parent. Other policies can depend on local inputs.
pub(super) fn viewer_policy() -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: [current_principal(atom_kind::USER)].into(),
            }]
            .into(),
        },
        ..empty_policy()
    }
}

impl Lower<'_, '_> {
    pub(super) fn policy(&mut self, path: &str, f: &Field, role: &str) -> Result<Option<PolicyId>> {
        let mut clauses = |role: &str| {
            let Some(value) = attribute(f, role) else {
                return Ok(None);
            };
            policy_clauses(value, |item| {
                Ok(match item {
                    Ty::Policy(key) => self.module_policy(key),
                    _ => atom(item, &self.policy_inputs),
                })
            })?
            .map(Some)
            .ok_or_else(|| {
                Error::error(
                    &self.graph.request.entry,
                    "PLAN-50",
                    format!("unresolved {role} policy on {path}"),
                )
            })
        };
        let Some(mut policy) = clauses(role)? else {
            return Ok(None);
        };
        // A write ceiling includes the read floor of the same declaration.
        if role == "MaxConfidentiality" {
            policy.extend(clauses("Confidential")?.into_iter().flatten());
        }
        let id = PolicyId(self.lock.policies.active[&policy_path(Some(&self.lock), path, role)]);
        let policy = PolicyDef {
            confidentiality: Confidentiality { clauses: policy },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        };

        self.plan.policies.insert(id, policy);
        Ok(Some(id))
    }

    /// Keeps each write condition independently addressable in the lock.
    /// The final ceiling conjoins them with the handler alternatives.
    pub(super) fn write_conditions(
        &mut self,
        path: &str,
        f: &Field,
        base: Option<PolicyId>,
        lent: bool,
    ) -> Result<Option<PolicyId>> {
        let mut id = self.writer(path, f, base, lent)?;
        for role in ["ownerPrincipal", "uiContract", "AddIntegrity"] {
            let paired = role == "uiContract" && attribute(f, "pairedContract").is_some();
            let Some(value) = attribute(f, if paired { "pairedContract" } else { role }) else {
                continue;
            };
            let mut condition = write_condition(role, value)
                .ok_or_else(|| policy_error(&format!("invalid {role} declaration on {path}")))?;
            let mut policy = id
                .or(base)
                .map_or_else(empty_policy, |id| self.plan.policies[&id].clone());
            if paired
                && self
                    .lock
                    .policies
                    .active
                    .contains_key(&format!("{path}:pairedContract"))
            {
                // Named reviews need a mandatory scalar condition. Bind it to
                // the handler so an update can distinguish an independent one.
                let handler = policy
                    .sole_handler()
                    .ok_or_else(|| policy_error("a paired contract requires one handler"))?;
                condition.parameters.push(AtomParameter::Int {
                    value: i64::from(handler.0),
                });
            }
            policy
                .authorized_writers
                .get_or_insert_with(|| Confidentiality {
                    clauses: Default::default(),
                })
                .clauses
                .insert(PolicyClause {
                    alternatives: [condition].into(),
                });
            id = Some(self.install_policy(
                path,
                if paired { "pairedContract" } else { role },
                policy,
            ));
        }
        Ok(id)
    }

    /// Records the fields among `columns` in which a press gives a command, if
    /// `f` declares this. A stored field has one label (LABEL-90), so only a
    /// field that is a text can keep the claim about it.
    fn declare_commands(
        &mut self,
        path: &str,
        f: &Field,
        columns: impl IntoIterator<Item = (FieldUse, TypeId)>,
    ) -> Result<()> {
        let writers = match attribute(f, "WriteAuthorizedBy") {
            Some(Ty::Tuple(items)) => items.as_slice(),
            Some(writer) => std::slice::from_ref(writer),
            None => return Ok(()),
        };
        let mut controls = Vec::new();
        for writer in writers {
            let (key, contract) = match writer {
                Ty::Writer(key) => (
                    key,
                    attribute(f, "pairedContract").or(attribute(f, "uiContract")),
                ),
                Ty::ReviewedWriter(key, contract) => (key, Some(contract.as_ref())),
                _ => continue,
            };
            let Some(contract) = contract.filter(|contract| contract.gives_command()) else {
                continue;
            };
            let action = write_condition("uiContract", contract);
            if let Some(contract) = action.and_then(|action| action.ui_contract())
                && let Some(handler) = self.writer_handler(key)
            {
                controls.push(CommandControl::new(handler, &contract));
            }
        }
        if controls.is_empty() {
            return Ok(());
        }
        let columns: Set<_> = columns
            .into_iter()
            .filter(|&(_, ty)| self.plan.is_text(ty))
            .map(|(column, _)| column)
            .collect();
        if columns.is_empty() {
            return Err(policy_error(&format!(
                "`CommandByAction` on {path} needs a text, or a list whose rows have a text field"
            )));
        }
        for control in controls {
            let declared = self.plan.interface.commands.entry(control).or_default();
            declared.extend(columns.iter().cloned());
        }
        Ok(())
    }

    fn writer_handler(&self, key: &Key) -> Option<HandlerId> {
        let Some(Expression::CallExpression(call)) = self.graph.initializer(key) else {
            return None;
        };
        let handler = self.handlers.get(&(key.0.clone(), call.span.start));
        handler.copied()
    }

    /// Resolves each writer by lexical binding into one clause of alternatives.
    ///
    /// The rows of another pattern can name a handler that this plan does not have. A
    /// card gets such rows, and a part gets the record of its page. This plan leaves that
    /// handler out. A clause without alternatives admits none of its handlers.
    fn writer(
        &mut self,
        path: &str,
        f: &Field,
        base: Option<PolicyId>,
        lent: bool,
    ) -> Result<Option<PolicyId>> {
        let Some(t) = attribute(f, "WriteAuthorizedBy") else {
            return Ok(None);
        };
        let fail = || policy_error(&format!("expected a declared handler on {path}"));
        let writers = match t {
            Ty::Tuple(items) if !items.is_empty() => items.as_slice(),
            _ => std::slice::from_ref(t),
        };
        let mut alternatives = Set::new();
        for writer in writers {
            let (key, requirement) = match writer {
                Ty::Writer(key) => (key, None),
                Ty::ReviewedWriter(key, contract) => (key, Some(contract)),
                _ => return Err(fail()),
            };
            let Some(Expression::CallExpression(call)) = self.graph.initializer(key) else {
                return Err(fail());
            };
            let handler = match self.handlers.get(&(key.0.clone(), call.span.start)) {
                Some(handler) => *handler,
                None if lent => continue,
                None => return Err(fail()),
            };
            let mut parameters = vec![AtomParameter::Int {
                value: i64::from(handler.0),
            }];
            let kind = if let Some(contract) = requirement {
                let action = write_condition("uiContract", contract)
                    .ok_or_else(|| policy_error(&format!("invalid UI contract on {path}")))?;
                parameters.extend(action.parameters);
                self.plan.interface.reviewed_writers.insert(handler);
                atom_kind::REVIEWED_HANDLER
            } else {
                atom_kind::HANDLER
            };
            alternatives.insert(PolicyAtom {
                kind,
                parameters,
                guards: Default::default(),
                evidence: Default::default(),
            });
        }
        let mut policy = empty_policy();
        if let Some(id) = base {
            policy.confidentiality = self.plan.policies[&id].confidentiality.clone();
        }
        // Replacing another writer's evidence requires an explicit floor
        // for the acting principal on the new value.
        if alternatives.len() > 1
            && let Some(kind) = f.attributes.iter().find_map(|(n, _)| match n.as_str() {
                "AuthoredByCurrentUser" => Some(atom_kind::AUTHORED_BY),
                "AuthoredForCurrentUser" => Some(atom_kind::AUTHORED_FOR),
                _ => None,
            })
        {
            policy.integrity = IntegrityExpr::Atom {
                atom: current_principal(kind),
            };
        }
        policy.authorized_writers = Some(Confidentiality {
            clauses: [PolicyClause { alternatives }].into(),
        });
        Ok(Some(self.install_policy(path, "authorizedWriters", policy)))
    }

    /// Reports a write through a field that a page passes to a child when
    /// the field's writer clause admits no handler of the child (LANG-120).
    pub(super) fn foreign_write(
        &self,
        id: HandlerId,
        sink: &Sink,
        writers: &Map<PolicyId, Vec<HandlerId>>,
    ) -> Option<Error> {
        let policy = sink.writers?;
        let condition = self
            .plan
            .policies
            .get(&policy)?
            .authorized_writers
            .as_ref()?;
        if !condition.clauses.iter().any(|c| c.alternatives.is_empty()) {
            return None;
        }
        let writers = writers.get(&policy).filter(|ids| !ids.is_empty())?;
        let name = |id: &HandlerId| {
            let names = &self.lock.handlers.active;
            let name = names.iter().find(|(_, number)| **number == id.0)?.0;
            Some(format!("`{}`", name.rsplit('#').next()?))
        };
        let allowed = writers
            .iter()
            .map(name)
            .collect::<Option<Vec<_>>>()?
            .join(" or ");
        let field = sink.name.strip_prefix("write to ").unwrap_or(&sink.name);
        let mut error = sink.at.clone();
        error.rule = "PLAN-50".into();
        error.message = format!(
            "{} may not write `{field}`. Only {allowed} may write this field. \
             Take a verb of the page as an input and call it from the view.",
            name(&id)?
        );
        Some(error)
    }

    fn install_policy(&mut self, path: &str, role: &str, mut policy: PolicyDef) -> PolicyId {
        policy.integrity = canonical_integrity(policy.integrity);
        let id = PolicyId(self.lock.policies.active[&policy_path(Some(&self.lock), path, role)]);
        self.plan.policies.insert(id, policy);
        id
    }

    fn claims(&mut self, path: &str, f: &Field, mut floor: Option<PolicyId>) -> Option<PolicyId> {
        for (wrapper, role, kind) in [
            (
                "AuthoredByCurrentUser",
                "authorship",
                atom_kind::AUTHORED_BY,
            ),
            (
                "AuthoredForCurrentUser",
                "authorship",
                atom_kind::AUTHORED_FOR,
            ),
            (
                "RepresentsCurrentUser",
                "representedPrincipal",
                atom_kind::REPRESENTS_PRINCIPAL,
            ),
        ] {
            if !f.attributes.iter().any(|(name, _)| name == wrapper) {
                continue;
            }
            let mut policy = floor.map_or_else(empty_policy, |id| self.plan.policies[&id].clone());
            let atom = current_principal(kind);
            if kind == atom_kind::REPRESENTS_PRINCIPAL {
                policy.represented_principal = Some(atom)
            } else {
                policy.authorship = Some(atom)
            }
            floor = Some(self.install_policy(path, role, policy));
        }
        floor
    }

    pub(super) fn requirement(&mut self, path: &str, f: &Field) -> Result<Option<PolicyId>> {
        let Some(t) = attribute(f, "RequiresIntegrity") else {
            return Ok(None);
        };
        let fail = || policy_error(&format!("unresolved integrity requirement on {path}"));
        let items = match t {
            Ty::Tuple(items) => items.as_slice(),
            value => std::slice::from_ref(value),
        };
        let mut terms = vec![];
        for item in items {
            if let Some(parameter) = certification(item) {
                terms.push(IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        kind: crate::POLICY_CERTIFIED,
                        parameters: vec![parameter],
                        guards: Map::new(),
                        evidence: Map::new(),
                    },
                });
                continue;
            }
            // A fixed author is a requirement on the stored value. Only the
            // authenticated principal can supply a new authorship attestation.
            if let Some(fields) = item.policy_fields()
                && fields.len() == 2
                && matches!(fields.get("kind").map(|f| &f.ty), Some(Ty::Literal(k)) if k.index_key() == b"authored-by")
                && let Some(Ty::Literal(subject)) = fields.get("subject").map(|f| &f.ty)
                && !subject.index_key().is_empty()
                && String::from_utf16(&subject.to_utf16()).is_ok()
            {
                terms.push(IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        kind: atom_kind::AUTHORED_BY,
                        parameters: vec![AtomParameter::Principal {
                            value: subject.clone(),
                        }],
                        guards: Map::new(),
                        evidence: Map::new(),
                    },
                });
                continue;
            }
            let kind = match item.principal_claim().ok_or_else(fail)? {
                "represents-principal" => atom_kind::REPRESENTS_PRINCIPAL,
                "authored-by" => atom_kind::AUTHORED_BY,
                "authored-for" => atom_kind::AUTHORED_FOR,
                _ => return Err(fail()),
            };
            terms.push(IntegrityExpr::Atom {
                atom: current_principal(kind),
            });
        }
        if terms.is_empty() {
            return Err(fail());
        }
        let policy = PolicyDef {
            integrity: IntegrityExpr::All { terms },
            ..empty_policy()
        };
        Ok(Some(self.install_policy(path, "requirement", policy)))
    }

    pub(super) fn read_type(&mut self, field: &FieldType) -> TypeId {
        if field.optional {
            self.ty(TypeDef::Optional { value: field.ty })
        } else {
            field.ty
        }
    }

    /// Verb inputs and interface members use the handler's sparse argument row.
    pub(super) fn verb_row(&mut self, event: &Ty) -> Result<(TypeId, Vec<String>)> {
        let mut fields = Map::new();
        let mut names = Vec::new();
        if let Some(args) = event.fields() {
            for (name, field) in args {
                let ty = self.scalar(&field.ty)?;
                fields.insert(FieldId(names.len() as u32), self.sparse_field(ty));
                names.push(name.clone());
            }
        } else if !matches!(event, Ty::Void | Ty::Undefined) {
            let ty = self.scalar(event)?;
            fields.insert(FieldId(0), self.sparse_field(ty));
            names.push("value".into());
        }
        Ok((self.ty(TypeDef::Row { fields }), names))
    }

    /// The type of a list that an expression makes. For a list of instances,
    /// [`Self::scalar`] gives the type of a stored list of members.
    pub(super) fn made(&mut self, t: &Ty) -> Result<TypeId> {
        let Ty::Array(item, _) = t else {
            return self.scalar(t);
        };
        let element = self.made(item)?;
        Ok(self.ty(TypeDef::Array { element }))
    }

    pub(super) fn scalar(&mut self, t: &Ty) -> Result<TypeId> {
        t.check_collection_key(|id| self.row_types.contains_key(id))
            .map_err(|msg| Error::error("", "PLAN-14", msg))?;
        let definition = match t {
            Ty::Writable(inner) => {
                let ty = self.scalar(inner)?;
                let field = FieldId(0);
                let row_type = self.ty(TypeDef::Row {
                    fields: [(field, field_type(ty))].into(),
                });
                TypeDef::Reference {
                    kind: RefKind::Writable { row_type, field },
                }
            }
            Ty::Verb(event) => {
                for (_, field) in event.fields().into_iter().flatten() {
                    if field
                        .attributes
                        .iter()
                        .any(|(n, _)| n != "RequiresMemberIntegrity")
                    {
                        return Err(policy_error("unsupported verb argument policy"));
                    }
                }
                let (row, _) = self.verb_row(event)?;
                let result = self.ty(TypeDef::Unit);
                let signature = self.ty(TypeDef::Signature {
                    parameters: vec![row],
                    result,
                });
                TypeDef::Reference {
                    kind: RefKind::Verb { signature },
                }
            }
            Ty::Optional(inner) => TypeDef::Optional {
                value: self.scalar(inner)?,
            },
            Ty::Temporal(kind) => return self.scalar(&kind.plain()),
            Ty::Null => return Ok(self.null_type()),
            Ty::Nullable(inner) => {
                let value = self.scalar(inner)?;
                return Ok(self.nullable(value));
            }
            Ty::Union(items) if items.iter().all(|t| matches!(t, Ty::Literal(_))) => {
                let names = items
                    .iter()
                    .filter_map(|t| {
                        if let Ty::Literal(name) = t {
                            Some(name.clone())
                        } else {
                            None
                        }
                    })
                    .collect::<Set<_>>();
                TypeDef::Enum {
                    cases: names
                        .into_iter()
                        .enumerate()
                        .map(|(i, name)| (i as u32, name))
                        .collect(),
                }
            }
            Ty::Union(items) if t.printable() || *t == Ty::space_subject() => {
                // Literal alternatives of the same primitive share a payload type.
                let mut types = Vec::new();
                for item in items.iter() {
                    let ty = self.scalar(item)?;
                    if !types.contains(&ty) {
                        types.push(ty);
                    }
                }
                if types.len() == 1 {
                    return Ok(types[0]);
                }
                TypeDef::Union {
                    cases: (0..).zip(types).collect(),
                }
            }
            Ty::Union(items) if items.iter().all(|t| matches!(t, Ty::Record(_))) => {
                let mut cases = Vec::new();
                for item in items.iter() {
                    // The functions of `dates.ts` use the plain types.
                    cases.push((item.undated(), self.scalar(item)?));
                }
                for (id, variants) in &self.variants {
                    if variants.len() == cases.len()
                        && cases.iter().all(|(item, _)| variants.contains(item))
                    {
                        return Ok(*id);
                    }
                }
                // The type of a call's result can list the cases of the handler's
                // result in another order. Both have to number them alike.
                let items: Vec<_> = cases.iter().map(|(item, _)| item.clone()).collect();
                if let Some(order) = self.variants.values().find_map(|v| same_tags(&items, v)) {
                    let mut order = order.into_iter();
                    cases.sort_by_cached_key(|_| order.next());
                }
                let (items, types): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
                let definition = TypeDef::Union {
                    cases: (0..).zip(types).collect(),
                };
                let id = TypeId(self.plan.types.len() as u32);
                self.plan.types.push(definition);
                self.variants.insert(id, items);
                return Ok(id);
            }
            Ty::Row(key, fields) if !self.row_types.contains_key(key) => {
                return self.scalar(&Ty::Record(fields.clone()));
            }
            Ty::Row(key, _) | Ty::Ref(key) => {
                let (file, id) = key;
                let span = self.graph.sources[file.as_str()].decls[id].span();
                let Some((row_type, shape)) = self.row_types.get(key) else {
                    return Err(self.graph.error(
                        file,
                        span,
                        "PLAN-14",
                        "row reference requires a linked relation and durable field IDs",
                    ));
                };
                if let Ty::Row(_, fs) = t
                    && **fs != *shape
                {
                    return Err(self.graph.error(
                        file,
                        span,
                        "PLAN-14",
                        "row reference has a different specialization",
                    ));
                }
                TypeDef::Reference {
                    kind: RefKind::RowRef {
                        row_type: *row_type,
                    },
                }
            }
            Ty::Instance(t) => TypeDef::Reference {
                kind: RefKind::Instance {
                    interface: self.contract(None, t)?,
                },
            },
            Ty::Pattern(i, o) => TypeDef::Reference {
                kind: RefKind::PatternRef {
                    interface: self.contract(Some(i), o)?,
                },
            },
            Ty::Array(element, _) if matches!(&**element, Ty::Instance(_)) => {
                let Ty::Instance(t) = &**element else {
                    unreachable!()
                };
                let interface = self.contract(None, t)?;
                self.ty(TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                });
                TypeDef::Reference {
                    kind: RefKind::Members { interface },
                }
            }
            Ty::Tuple(items) => {
                let types = items
                    .iter()
                    .map(|t| self.scalar(t))
                    .collect::<Result<Vec<_>>>()?;
                return Ok(self.layout(&types));
            }
            Ty::Array(element, _) => TypeDef::Array {
                element: self.scalar(element)?,
            },
            Ty::Match(groups) => return self.match_type(groups),
            Ty::Record(fields) | Ty::Headers(fields) => {
                let mut names = Vec::with_capacity(fields.len());
                let mut slots = Map::new();
                for (name, field) in fields.iter() {
                    if !field.attributes.is_empty() {
                        return Err(policy_error(
                            "nested record policies require a separate column",
                        ));
                    }
                    // An inferred `undefined` has no payload. Leaving its slot
                    // out lets row creation apply the destination's default.
                    if matches!(field.ty, Ty::Undefined) {
                        continue;
                    }
                    let optional = matches!(field.ty, Ty::Optional(_));
                    let ty = self.scalar(match &field.ty {
                        Ty::Optional(t) => t,
                        other => other,
                    })?;
                    slots.insert(
                        names.len() as u32,
                        FieldType {
                            optional,
                            ..field_type(ty)
                        },
                    );
                    names.push(name.clone());
                }
                return Ok(self.record_type(names, slots));
            }
            Ty::Set(t) => TypeDef::Set {
                element: self.scalar(t)?,
            },
            Ty::Map(k, v) => TypeDef::Map {
                key: self.scalar(k)?,
                value: self.scalar(v)?,
            },
            Ty::Vector(s) => {
                let Ty::Literal(sink) = s.as_ref() else {
                    return Err(policy_error("expected a literal vector sink"));
                };
                TypeDef::Vector {
                    source: if sink.index_key() == b"numbers" {
                        VectorSource::Numbers
                    } else {
                        VectorSource::Embedding {
                            sink: std::str::from_utf8(sink.index_key())
                                .map_err(|_| policy_error("invalid vector sink"))?
                                .to_owned(),
                            repeatable: true,
                        }
                    },
                }
            }
            Ty::Number | Ty::Numeric(_) => TypeDef::Number,
            Ty::Bool | Ty::Boolean(_) => TypeDef::Bool,
            Ty::Text | Ty::String | Ty::Literal(_) => TypeDef::String,
            Ty::Bytes => TypeDef::Bytes,
            Ty::Opaque => TypeDef::Opaque,
            Ty::Int | Ty::IntLiteral(_) => TypeDef::Int,
            Ty::Principal => TypeDef::Principal,
            Ty::Blob => TypeDef::Blob,
            _ => {
                return Err(Error::error(
                    "",
                    "PLAN-14",
                    format!("Unsupported value type `{}`.", t.shape()),
                ));
            }
        };
        Ok(self.ty(definition))
    }

    pub(super) fn schema(
        &mut self,
        root: &str,
        rows: Vec<Row>,
        file: &str,
        declared: Span,
        space_root: bool,
    ) -> Result<()> {
        for row in &rows {
            if row.key.is_none() && row.collection.is_none() && row.scope == Scope::PerSpace {
                for (name, f) in &row.fields {
                    if (f.ty == Ty::Principal
                        || matches!(&f.ty, Ty::Array(t,_) if **t==Ty::Principal))
                        && wish(f).is_none()
                    {
                        let id = InputId(self.lock.exports.active[&format!("input:{root}.{name}")]);
                        self.policy_inputs.insert(name.clone(), id);
                    }
                }
            }
        }
        // A row reference names one storage relation. If two collections
        // share a declaration, only a value from a particular collection
        // identifies the relation. A bare use of the type is a record.
        let mut reserved = Map::new();
        let mut ambiguous = Set::new();
        // Reserve row indices first so recursive edges terminate at a reference.
        for row in &rows {
            if let Some(key) = &row.key {
                let id = TypeId(self.plan.types.len() as u32);
                // Reserve a slot that no type can intern before the row is filled.
                self.plan.types.push(TypeDef::Optional { value: id });
                reserved.insert(row.path.clone(), id);
                if self
                    .row_types
                    .insert(key.clone(), (id, row.fields.clone()))
                    .is_some()
                {
                    ambiguous.insert(key.clone());
                }
            }
        }
        for key in ambiguous {
            self.row_types.remove(&key);
        }
        // Install referenced schemas before any input that uses them.
        let mut rows = rows;
        let mut shared = Set::new();
        for row in rows
            .iter()
            .filter(|r| r.key.is_none() && r.collection.is_none())
        {
            let relation = RelationId(self.lock.relations.active[&row.path]);
            self.providers.rows.insert(relation, row.clone());
            for name in row.fields.keys() {
                let input = InputId(self.lock.exports.active[&format!("state:{root}.{name}")]);
                if let Some((source, _)) = self.providers.fields.get(&input) {
                    shared.insert(*source);
                }
            }
        }
        rows.extend(shared.iter().map(|id| self.providers.rows[id].clone()));
        rows.sort_by_key(|r| {
            r.key.is_none() && !shared.contains(&RelationId(self.lock.relations.active[&r.path]))
        });
        for row in rows {
            let relation = RelationId(self.lock.relations.active[&row.path]);
            let within = row.path.strip_prefix(root);
            let lent = within.is_none_or(|rest| !rest.starts_with(['.', '/']));
            let mut fields = Map::new();
            let mut policies = RelationPolicies::default();
            for (name, f) in &row.fields {
                let parent = if row.collection.is_some() || row.key.is_some() {
                    row.path.as_str()
                } else {
                    row.path
                        .rsplit_once('/')
                        .ok_or_else(|| policy_error("missing singleton owner"))?
                        .0
                };
                let path = format!("{parent}.{name}");
                let field = FieldId(self.lock.fields[&relation.0].active[name]);
                if row.collection.is_some() {
                    let local = scope(f).map_err(|msg| policy_error(&msg))?;
                    if local != Scope::PerSpace {
                        self.plan
                            .interface
                            .field_scopes
                            .insert(FieldUse { relation, field }, local);
                    }
                }
                // DATA-43 and VIEW-77 keep Members in the interface relation.
                // A singleton that also holds ordinary fields has no stored
                // scalar in the member collection's slot.
                // A wish finds its list elsewhere, so a row that is older than the
                // input needs no value for it.
                let optional = matches!(f.ty, Ty::Optional(_))
                    || row.collection.is_none() && wishes_records(f)
                    || (row.collection.is_none()
                        && matches!(&f.ty, Ty::Array(element, _) if matches!(&**element,Ty::Instance(_))));
                let storage = if attribute_present(f) {
                    if matches!(&f.ty,Ty::Optional(t) if matches!(**t,Ty::Text)) {
                        return Err(Error::error(
                            "",
                            "PLAN-80",
                            "Presence cannot contain collaborative text",
                        ));
                    }
                    StorageClass::Presence
                } else if matches!(&f.ty, Ty::Text)
                    || matches!(&f.ty,Ty::Writable(t) if **t==Ty::Text)
                {
                    StorageClass::CollaborativeText
                } else {
                    StorageClass::Column
                };
                let held = match &f.ty {
                    Ty::Optional(t) if row.collection.is_some() => t,
                    Ty::Optional(t) => writable_input(&f.ty).unwrap_or(t),
                    Ty::Writable(t) => t,
                    other => other,
                };
                let optional = optional || matches!(held, Ty::Optional(_));
                let ty = self.scalar(match held {
                    Ty::Optional(t) => t,
                    other => other,
                })?;
                if optional && !attribute_present(f) && attribute(f, "Default").is_some() {
                    return Err(policy_error("optional fields cannot also have defaults"));
                }
                let own = FieldUse { relation, field };
                // The provider of a wished list stores its rows.
                if self.plan.interface.field_scopes.contains_key(&own)
                    && row.collection.as_ref().is_some_and(|f| wish(f).is_none())
                    && !(optional || attribute_present(f))
                    && attribute(f, "Default").is_none()
                {
                    let list = parent.rsplit('.').next().unwrap_or(parent);
                    let message = format!(
                        "Each person or session has its own value for `{name}` of the rows of \
                         `{list}`, and the field has no `Default`. Whoever has no value yet sees \
                         nothing in its place. An event that needs the value fails. Declare it \
                         as `{name}?` to handle this case"
                    );
                    self.notice(file, declared, "DATA-23", &message);
                }
                let default = attribute(f, "Default")
                    .map(|value| self.default_value(ty, value))
                    .transpose()?
                    .map(|literal| self.constant(ty, literal));
                let floor = self.policy(&path, f, "Confidential")?;
                if !lent
                    && row.scope == Scope::PerSpace
                    && row.collection.is_none()
                    && row.key.is_none()
                    && floor.is_some_and(|id| {
                        self.plan.policies[&id].confidentiality == viewer_policy().confidentiality
                    })
                {
                    self.notice(file, declared, "D18", &crate::advice::shared(name));
                }
                let write_ceiling = self.policy(&path, f, "MaxConfidentiality")?;
                let policy = if row.collection.is_some() || row.key.is_some() {
                    row_policy(f)
                } else {
                    None
                };
                let write_ceiling = self
                    .write_conditions(
                        &path,
                        policy.as_ref().unwrap_or(f),
                        write_ceiling.or(floor),
                        lent,
                    )?
                    .or(write_ceiling);
                self.declare_commands(&path, f, [(FieldUse { relation, field }, ty)])?;
                let floor = self.claims(&path, f, floor);
                let requirement = self.requirement(&path, f)?;
                fields.insert(
                    field,
                    FieldDef {
                        ty: FieldType {
                            ty,
                            optional,
                            requires_integrity: requirement,
                        },
                        nested_path: None,
                        storage,
                        default,
                        floor,
                        write_ceiling,
                    },
                );
            }
            let definition = TypeDef::Row {
                fields: fields.iter().map(|(&id, d)| (id, d.ty.clone())).collect(),
            };
            let row_type = if let Some(&id) = reserved.get(&row.path) {
                self.plan.types[id.0 as usize] = definition;
                id
            } else {
                let id = self.ty(definition);
                // A stored row parameter names a relation, including in a
                // search key. Keep anonymous lists with equal fields distinct
                // just as the slots reserved for named rows above do.
                if self.plan.relations.values().any(|r| r.row_type == id) {
                    let distinct = TypeId(self.plan.types.len() as u32);
                    self.plan.types.push(self.plan.types[id.0 as usize].clone());
                    distinct
                } else {
                    id
                }
            };
            let allow_skip = row
                .collection
                .as_ref()
                .is_some_and(|f| f.attributes.iter().any(|(n, _)| n == "AllowListingSkip"));
            if let Some(f) = row.collection {
                // Do not decide this from the lock. An output of the same name
                // can have a policy there, with other readers.
                let path = row
                    .input
                    .as_ref()
                    .filter(|_| row.input_floor)
                    .map(|name| format!("{root}.{name}"))
                    .unwrap_or(row.floor);
                policies.declared_floor = self.policy(&path, &f, "Confidential")?;
                policies.existence = policies.declared_floor;
                policies.authorized_writers = self.write_conditions(&row.path, &f, None, lent)?;
                let columns = fields.iter();
                let columns =
                    columns.map(|(&field, def)| (FieldUse { relation, field }, def.ty.ty));
                self.declare_commands(&row.path, &f, columns)?;
                policies.write_ceiling = self
                    .policy(&row.path, &f, "MaxConfidentiality")?
                    .or(policies.declared_floor);

                if let Some(name) = row.input {
                    let path = format!("{root}.{name}");
                    let input = InputId(self.lock.exports.active[&format!("input:{path}")]);
                    let default = if path == row.path {
                        attribute(&f, "Default")
                    } else {
                        None
                    };
                    if let Some(Ty::Tuple(items)) = default
                        && !items.is_empty()
                    {
                        if !self.entry && !space_root {
                            let pattern = root.rsplit(['#', '/']).next().unwrap_or(root);
                            return Err(policy_error(&format!(
                                "`{name}` of `{pattern}` declares starting rows, which only an entry pattern or the root of a new space can do. Default it to `[]`, and write the rows where a handler creates the instance, as in `{pattern}({{ {name}: [{{ ... }}] }})`."
                            )));
                        }
                        if row.scope != Scope::PerSpace
                            || f.attributes
                                .iter()
                                .any(|(name, _)| !matches!(name.as_str(), "Default" | "PerSpace"))
                            || row
                                .fields
                                .values()
                                .any(|column| !column.attributes.is_empty())
                            || !fields
                                .values()
                                .all(|field| is_plain_scalar(&self.plan.types, field.ty.ty))
                        {
                            return Err(policy_error(
                                "starting rows require a per-space collection of plain scalar fields without policies",
                            ));
                        }
                        let mut rows = Vec::with_capacity(items.len());
                        for item in items.iter() {
                            let Ty::Record(record) = item else {
                                return Err(policy_error("expected a literal collection row"));
                            };
                            let mut values = Vec::with_capacity(record.len());
                            for (name, value) in record.iter() {
                                let field = self.lock.fields[&relation.0].active[name];
                                let ty = fields[&FieldId(field)].ty.ty;
                                values.push(LiteralField {
                                    field,
                                    value: self.default_value(ty, &value.ty)?,
                                });
                            }
                            values.sort_by_key(|v| v.field);
                            rows.push(Literal::Record { fields: values });
                        }
                        self.plan
                            .interface
                            .collection_defaults
                            .insert(relation, CollectionDefault { input, rows });
                    }
                    let (ty, kind, default) = if let Some(Ty::Tuple(_)) = default {
                        let element = self.ty(TypeDef::Reference {
                            kind: RefKind::RowRef { row_type },
                        });
                        let ty = self.ty(TypeDef::Array { element });
                        (
                            ty,
                            InputKind::Value,
                            Some(self.constant(ty, Literal::Array { elements: vec![] })),
                        )
                    } else {
                        if default.is_some() {
                            return Err(policy_error(
                                "use a tuple of literal rows for a collection default",
                            ));
                        }
                        (
                            self.ty(TypeDef::Reference {
                                kind: RefKind::Collection { row_type },
                            }),
                            InputKind::Reference {
                                reads: Set::new(),
                                writes: Set::new(),
                            },
                            None,
                        )
                    };
                    self.plan.inputs.insert(
                        input,
                        InputDef {
                            wish: None,
                            scope: None,
                            ty,
                            kind,
                            default,
                            requires_integrity: None,
                        },
                    );
                    self.state.insert(
                        name,
                        Slot {
                            explicit_ref: false,
                            input,
                            writable: None,
                            relation,
                            field: None,
                        },
                    );
                }
            } else if row.key.is_none() && !shared.contains(&relation) {
                for name in row.fields.keys() {
                    let path = format!("{root}.{name}");
                    let input = InputId(self.lock.exports.active[&format!("input:{path}")]);
                    let writable = InputId(self.lock.exports.active[&format!("state:{path}")]);
                    let field = FieldId(self.lock.fields[&relation.0].active[name]);
                    let (relation, field, row_type, def) =
                        if let Some(&(provider, id)) = self.providers.fields.get(&writable) {
                            let source = &self.plan.relations[&provider];
                            let def = &source.fields[&id];
                            let local = &fields[&field];
                            if def.ty != local.ty
                                || def.storage != local.storage
                                || source.scope != row.scope
                                || [local.floor, local.write_ceiling]
                                    .into_iter()
                                    .zip([def.floor, def.write_ceiling])
                                    .any(|(a, b)| {
                                        a.is_some()
                                            && a.map(|i| &self.plan.policies[&i])
                                                != b.map(|i| &self.plan.policies[&i])
                                    })
                            {
                                return Err(policy_error(
                                    "incompatible writable field type, scope or policy",
                                ));
                            }
                            (provider, id, source.row_type, def.clone())
                        } else {
                            (relation, field, row_type, fields[&field].clone())
                        };
                    // A member input still requires its collection binding.
                    let value_ty = match self.plan.types[def.ty.ty.0 as usize] {
                        TypeDef::Reference {
                            kind: RefKind::Members { .. },
                        } => def.ty.ty,
                        _ if wishes_records(&row.fields[name])
                            && !matches!(row.fields[name].ty, Ty::Optional(_)) =>
                        {
                            def.ty.ty
                        }
                        _ => self.read_type(&def.ty),
                    };
                    // The entry reads a stored handle through its owning
                    // field. A child receives a row directly from its caller.
                    let (ty, kind) = match self.plan.types[value_ty.0 as usize] {
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. },
                        } if self.entry => (
                            self.ty(TypeDef::Reference {
                                kind: RefKind::FieldRef { row_type, field },
                            }),
                            InputKind::Reference {
                                reads: [field].into(),
                                writes: Set::new(),
                            },
                        ),
                        TypeDef::Reference {
                            kind: RefKind::RowRef { row_type },
                        } => {
                            let TypeDef::Row { fields } = &self.plan.types[row_type.0 as usize]
                            else {
                                return Err(policy_error("unresolved input row"));
                            };
                            (
                                value_ty,
                                InputKind::Reference {
                                    reads: fields.keys().copied().collect(),
                                    writes: Set::new(),
                                },
                            )
                        }
                        TypeDef::Reference {
                            kind:
                                RefKind::Instance { .. }
                                | RefKind::Verb { .. }
                                | RefKind::PatternRef { .. }
                                | RefKind::Members { .. },
                        } => (
                            value_ty,
                            InputKind::Reference {
                                reads: Set::new(),
                                writes: Set::new(),
                            },
                        ),
                        _ if def.storage == StorageClass::CollaborativeText => (
                            self.ty(TypeDef::Reference {
                                kind: RefKind::FieldRef { row_type, field },
                            }),
                            InputKind::Reference {
                                reads: [field].into(),
                                writes: Set::new(),
                            },
                        ),
                        _ => (value_ty, InputKind::Value),
                    };
                    self.plan.inputs.insert(
                        input,
                        InputDef {
                            wish: wish(&row.fields[name]),
                            scope: Some(row.scope),
                            ty,
                            kind,
                            default: if matches!(
                                def.storage,
                                StorageClass::CollaborativeText | StorageClass::Presence
                            ) {
                                None
                            } else {
                                def.default
                            },
                            requires_integrity: def.ty.requires_integrity,
                        },
                    );
                    let ty = self.ty(TypeDef::Reference {
                        kind: RefKind::Writable { row_type, field },
                    });
                    // The executor materializes a writable reference from this
                    // internal binding. Each handler declares its actual uses.
                    self.plan.inputs.insert(
                        writable,
                        InputDef {
                            wish: None,
                            scope: None,
                            ty,
                            kind: InputKind::Reference {
                                reads: [field].into(),
                                writes: [field].into(),
                            },
                            default: None,
                            requires_integrity: None,
                        },
                    );
                    self.state.insert(
                        name.clone(),
                        Slot {
                            explicit_ref: writable_input(&row.fields[name].ty).is_some(),
                            input,
                            writable: Some(writable),
                            relation,
                            field: Some(field),
                        },
                    );
                }
            }
            let owner_column = row
                .fields
                .iter()
                .find(|(_, f)| f.default && f.ty == Ty::Principal)
                .map(|(name, _)| FieldId(self.lock.fields[&relation.0].active[name]));
            let kind = if owner_column.is_some() {
                let mut subjects = fields.iter().filter(|(_, f)| {
                    !f.ty.optional
                        && matches!(
                            self.plan.types[f.ty.ty.0 as usize],
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        )
                });
                let Some((&subject, _)) = subjects.next() else {
                    return Err(policy_error("a statement requires a subject reference"));
                };
                if subjects.next().is_some() {
                    return Err(policy_error("ambiguous statement subject"));
                }
                RowKind::Statement { subject }
            } else {
                RowKind::Record
            };
            if allow_skip {
                self.plan.interface.listing_relations.insert(relation);
            }
            self.plan.relations.insert(
                relation,
                RelationDef {
                    row_type,
                    kind,
                    scope: row.scope,
                    fields,
                    owner_column,
                    policies,
                    allow_skip,
                    indexes: Map::new(),
                    source: RelationSource::Stored,
                },
            );
        }
        Ok(())
    }
}

impl Lower<'_, '_> {
    fn module_policy(&mut self, key: &Key) -> Option<PolicyAtom> {
        let symbol = self.graph.sources[key.0.as_str()]
            .value_exports
            .get(&key.1)?
            .first()?;
        let record = self.graph.analysis[&key.0].exchange.policies.get(symbol)?;
        let policy = crate::types::exchange::portable(&record.manifest)?;
        let parameters = vec![
            AtomParameter::Digest {
                bytes: policy.module,
            },
            AtomParameter::Text {
                value: policy.symbol.clone(),
            },
            AtomParameter::Digest {
                bytes: record.policy_digest,
            },
        ];
        self.plan
            .interface
            .module_policies
            .insert(record.policy_digest, policy);
        Some(PolicyAtom {
            kind: atom_kind::MODULE_POLICY,
            parameters,
            guards: Default::default(),
            evidence: Default::default(),
        })
    }

    pub(super) fn bind_operations(&mut self) -> Result<()> {
        for (&id, (file, name)) in &self.operations {
            let Some(source) = self.graph.analysis.get(file) else {
                continue;
            };
            for record in source.exchange.policies.values() {
                let Some(policy) = self
                    .plan
                    .interface
                    .module_policies
                    .get(&record.policy_digest)
                else {
                    continue;
                };
                let symbol = Text::from(name.as_str());
                if policy.mentions(&symbol) {
                    let module = policy.module;
                    let binding = transformation_binding(&self.plan, id, &module, &symbol)
                        .map_err(|_| policy_error("invalid exchange operation"))?;
                    self.plan.interface.transformations.insert(
                        id,
                        Transformation {
                            module,
                            symbol,
                            binding,
                        },
                    );
                }
            }
        }
        Ok(())
    }
}

/// Finds the place of each record in `variants`, if both lists name the same
/// records with the same tags.
fn same_tags(items: &[Ty], variants: &[Ty]) -> Option<Vec<usize>> {
    if items.len() != variants.len() {
        return None;
    }
    items.first()?.fields()?.keys().find_map(|key| {
        let place = |item: &Ty| {
            let fields = item.fields()?;
            let Ty::Literal(tag) = &fields.get(key)?.ty else {
                return None;
            };
            Ty::tagged_case(items, key, tag)?;
            let place = Ty::tagged_case(variants, key, tag)?;
            fields
                .keys()
                .eq(variants[place].fields()?.keys())
                .then_some(place)
        };
        items.iter().map(place).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::Budget;
    use commonfabric_core_kernel::Atom;

    fn user(subject: Ty) -> Ty {
        Ty::record([
            (
                "type",
                Ty::Literal("https://commonfabric.org/cfc/atom/User".into()),
            ),
            ("subject", subject),
        ])
    }

    fn clause(term: Ty) -> Ty {
        Ty::Tuple(vec![term].into())
    }

    #[test]
    fn read_floor_and_write_ceiling_keep_disjunctions() {
        let mut field = Field::new(Ty::Number);
        let team = Ty::AnyOf(
            vec![
                user(Ty::Literal("alice".into())),
                user(Ty::Literal("bob".into())),
                user(Ty::Literal("alice".into())),
            ]
            .into(),
        );
        field
            .attributes
            .push(("Confidential".into(), Some(clause(team))));
        let mut budget = Budget(8192);
        let floor = field
            .declared_label(false, &mut budget, "main.tsx")
            .unwrap();
        let readers = vec![Atom::User("alice".into()), Atom::User("bob".into())];
        assert!(!floor.runtime);
        assert_eq!(
            floor.fixed.as_ref().unwrap().confidentiality,
            std::slice::from_ref(&readers)
        );
        assert_eq!(floor.work, 1 + 2 + "alice".len() + "bob".len());

        field.attributes.push((
            "MaxConfidentiality".into(),
            Some(clause(user(Ty::Literal("carol".into())))),
        ));
        let read = field
            .declared_label(false, &mut budget, "main.tsx")
            .unwrap();
        assert!(read.runtime);
        assert_eq!(read.fixed, floor.fixed);
        let write = field.declared_label(true, &mut budget, "main.tsx").unwrap();
        assert!(!write.runtime);
        assert_eq!(
            write.fixed.unwrap().confidentiality,
            [readers, vec![Atom::User("carol".into())]]
        );
    }

    #[test]
    fn an_unresolved_alternative_defers_the_whole_clause() {
        for subject in [
            Ty::CurrentPrincipal,
            Ty::record([("input", Ty::Literal("members".into()))]),
        ] {
            let mut field = Field::new(Ty::String);
            let team = Ty::AnyOf(vec![user(Ty::Literal("alice".into())), user(subject)].into());
            field
                .attributes
                .push(("Confidential".into(), Some(clause(team))));
            for write in [false, true] {
                let label = field
                    .declared_label(write, &mut Budget(8192), "main.tsx")
                    .unwrap();
                assert!(label.runtime);
                assert_eq!(label.fixed, None);
            }
        }
    }

    #[test]
    fn a_ceiling_alone_does_not_set_the_read_floor() {
        let mut field = Field::new(Ty::Number);
        let mut budget = Budget(8192);
        let ceiling = Ty::record([
            (
                "type",
                Ty::Literal("https://commonfabric.org/cfc/atom/Service".into()),
            ),
            ("subject", Ty::Literal("mail".into())),
        ]);
        field
            .attributes
            .push(("MaxConfidentiality".into(), Some(clause(ceiling))));
        let read = field
            .declared_label(false, &mut budget, "main.tsx")
            .unwrap();
        assert!(read.runtime);
        assert_eq!(read.fixed, Some(Default::default()));
        let write = field.declared_label(true, &mut budget, "main.tsx").unwrap();
        assert!(!write.runtime);
        assert_eq!(
            write.fixed.unwrap().confidentiality,
            [vec![Atom::Service("mail".into())]]
        );

        field.attributes.push(("MaxConfidentiality".into(), None));
        let duplicate = field.declared_label(true, &mut budget, "main.tsx").unwrap();
        assert!(duplicate.runtime);
        assert_eq!(duplicate.fixed, None);
    }

    #[test]
    fn storage_scope_alone_is_public_and_writer_checks_stay_live() {
        let mut field = Field::new(Ty::Bool);
        field.attributes.push(("PerSession".into(), None));
        let mut budget = Budget(8192);
        let public = field
            .declared_label(false, &mut budget, "main.tsx")
            .unwrap();
        assert!(!public.runtime);
        assert_eq!(public.fixed, Some(Default::default()));
        field.attributes.push((
            "RequiresIntegrity".into(),
            Some(clause(Ty::CurrentPrincipal)),
        ));
        let write = field.declared_label(true, &mut budget, "main.tsx").unwrap();
        assert!(write.runtime);
        assert_eq!(write.fixed, None);
    }

    #[test]
    fn a_policy_charges_the_principal_bytes_before_copying_them() {
        let mut field = Field::new(Ty::Number);
        let name = "a".repeat(4096);
        field.attributes.push((
            "Confidential".into(),
            Some(clause(user(Ty::Literal(name.as_str().into())))),
        ));
        let error = field
            .declared_label(false, &mut Budget(1024), "main.tsx")
            .unwrap_err();
        assert_eq!(error.rule, "D16");
        assert_eq!(error.file, "main.tsx");
    }

    #[test]
    fn singleton_connectives_disappear_inside_compound_requirements() {
        let atom = IntegrityExpr::Atom {
            atom: current_principal(atom_kind::AUTHORED_BY),
        };
        let wrapped = IntegrityExpr::Any {
            terms: vec![IntegrityExpr::All {
                terms: vec![atom.clone()],
            }],
        };
        let empty = IntegrityExpr::All { terms: vec![] };
        let other = IntegrityExpr::Any {
            terms: vec![atom.clone(), empty],
        };
        assert_eq!(
            canonical_integrity(IntegrityExpr::All {
                terms: vec![wrapped, other.clone()]
            }),
            IntegrityExpr::All {
                terms: vec![atom, other]
            }
        );
    }
}
