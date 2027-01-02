//! Resolves projections, restricted delivery and ordered append operations.

use super::*;
use crate::{directory::application::passed_on, exec_core::diagnostics};
use commonfabric_core_exec::availability::Reason;
use commonfabric_core_exec::eval::member::{self, FailedRead, Member, Rows};
use commonfabric_core_exec::eval::with_presence;
use commonfabric_core_exec::runtime::{ArraySource, ListingOmission, Staged, WithheldSource};
use commonfabric_core_kernel::{Clearance, Label, LedBy, TimedLabel};
use commonfabric_core_verify::{MemberResult, StoredRow, Translation};

/// Translating an export and projecting the rows it names share this allowance.
const EXPORT_FUEL: u64 = 16_777_216;

/// An export resolved at the same policy position as its reader.
pub struct Projection {
    pub(super) view: ViewId,
    pub datum: Datum,
    /// The rows that `datum` names and that its reader can lack.
    pub rows: Rows,
    remaining: u64,
    pub(super) provider: PlanHash,
    pub(crate) instance: Id,
    // A delegated listing is indexed by its wrapper. Integrity and setter
    // checks still use the declaring instance and plan.
    pub(crate) occurrence: Id,
}

/// A member's value, or why its reader gets none.
pub type MemberOutcome<T> = Result<T, Unreadable>;

/// Why a reader gets no value for a member.
pub enum Unreadable {
    /// The label of the reason (VIEW-83). It is public when the reader may
    /// not learn the reason.
    Refused(TimedLabel),
    /// The label of the reason. The value can still arrive.
    Syncing(TimedLabel),
    /// The provider lacks the value, or has it with another type than its reader
    /// asks for. No label decides this, and waiting does not change it (VIEW-80).
    Missing(TimedLabel),
    /// The space whose values an evaluation that can decide a commit may not
    /// read. This says nothing about the member itself.
    Withheld(WithheldSource),
}

/// A member's value for one reader.
pub(crate) struct Exported {
    pub value: Datum,
    /// The rows that the value names and that the reader can lack.
    pub rows: Rows,
    /// Whether another space holds the value, and only the readers of that
    /// space limit who can read it.
    pub plain: bool,
}

/// Moves an export, or the label of its reason, into the reader's dictionary.
pub(crate) fn transfer_export(
    export: MemberOutcome<Projection>,
    origin: RowOrigin,
    source: &LabelDictionary,
    labels: &mut LabelDictionary,
    audience: &TimedLabel,
) -> HostResult<MemberOutcome<Exported>> {
    use commonfabric_core_exec::across::{transfer_observing, unrestricted};
    let mut transfer = |reason| {
        let reason = Datum::new(Value::Undefined, reason);
        checked(transfer_observing(&reason, source, labels, audience)).map(|datum| datum.label)
    };
    Ok(match export {
        Ok(mut export) => {
            if let RowOrigin::Elsewhere(handle) = origin {
                member::rename_rows(&mut export.datum, &mut export.rows, handle);
            }
            Ok(Exported {
                value: checked(transfer_observing(&export.datum, source, labels, audience))?,
                rows: transfer_rows(export.rows, source, labels, audience)?,
                plain: unrestricted(&export.datum, source),
            })
        }
        Err(Unreadable::Refused(reason)) => Err(Unreadable::Refused(transfer(reason)?)),
        Err(Unreadable::Syncing(reason)) => Err(Unreadable::Syncing(transfer(reason)?)),
        Err(Unreadable::Missing(reason)) => Err(Unreadable::Missing(transfer(reason)?)),
        Err(Unreadable::Withheld(source)) => Err(Unreadable::Withheld(source)),
    })
}

/// Moves the rows of an export into the reader's dictionary, as its value.
fn transfer_rows(
    rows: Rows,
    source: &LabelDictionary,
    labels: &mut LabelDictionary,
    audience: &TimedLabel,
) -> HostResult<Rows> {
    let mut transfer = |datum: &Datum| {
        checked(commonfabric_core_exec::across::transfer_observing(
            datum, source, labels, audience,
        ))
    };
    rows.into_iter()
        .map(|(key, row)| {
            let existence = transfer(&Datum::new(Value::Undefined, row.existence))?.label;
            let fields = row.fields.iter();
            let fields = fields
                .map(|(&field, value)| Ok((field, transfer(value)?)))
                .collect::<HostResult<_>>()?;
            Ok((key, LiveRow { existence, fields }))
        })
        .collect()
}

/// A spread can expose fields and methods from different providers.
#[derive(Default)]
pub struct MemberSelection {
    pub fields: BTreeSet<ExportFieldId>,
    pub queries: BTreeSet<ExportQueryId>,
}

/// Admits a session to read one space. There is one only for a session that may read
/// there, with its own role or for a person who lets it read as the person (IDENT-24).
#[derive(Clone, Copy)]
pub struct SpaceAccess {
    role: Option<Role>,
}

impl SpaceAccess {
    /// `role` is the session's own. `for_person` tells that it reads the space for
    /// somebody who may.
    pub fn new(role: Option<Role>, for_person: bool) -> Option<Self> {
        (for_person || role.is_some_and(Role::can_read)).then_some(Self { role })
    }

    /// Limits the displayed role after establishing access to the space.
    pub(crate) fn with_role(self, role: Option<Role>) -> Self {
        Self {
            role: self.role.min(role),
        }
    }

    /// The role that a pattern shows its reader. Reading for a person gives none.
    pub fn role(self) -> Option<Role> {
        self.role
    }
}

/// The dictionary can differ even when the reader and provider share a space.
/// A row the reader lent the provider keeps its name in that space.
#[derive(Clone, Copy)]
pub enum RowOrigin {
    Here,
    Elsewhere(Id),
}

/// What a reader projects of one instance. Several values can name the same
/// instance, so nothing here depends on the label of one of them. Each read
/// adds the label of the handle that it used.
pub struct ReferenceSite {
    pub handle: Id,
    /// Fields from one declaring plan, or the whole local interface.
    pub selected: Option<MemberSelection>,
    pub interface: InterfaceId,
    pub access: SpaceAccess,
    /// The readers of the instance's space, or the label of its existence in the
    /// reader's own space. It guards availability even when an export is absent.
    pub audience: TimedLabel,
    /// The label of the inputs through which the instance passes on the selected
    /// fields. The reader's role in the space does not depend on them.
    pub path: Label,
}

impl ReferenceSite {
    /// Whether a later read can ask the provider.
    pub(crate) fn asks(&self, reader: &VerifiedPlan) -> bool {
        self.methods(reader).next().is_some() || self.windows(reader).next().is_some()
    }

    pub(crate) fn windows<'a>(
        &'a self,
        reader: &'a VerifiedPlan<'_>,
    ) -> impl Iterator<Item = (ExportFieldId, &'a ContractField)> {
        reader.interface.requires[&self.interface]
            .outputs
            .iter()
            .filter_map(|(&id, field)| {
                (reader.array_type(field).is_some()
                    && self
                        .selected
                        .as_ref()
                        .is_none_or(|s| s.fields.contains(&id))
                    && reader.reads_window(self.interface, Some(id)))
                .then_some((id, field))
            })
    }

    pub(crate) fn methods<'a>(
        &'a self,
        reader: &'a VerifiedPlan<'_>,
    ) -> impl Iterator<Item = (ExportQueryId, &'a ContractQuery)> {
        reader.interface.requires[&self.interface]
            .queries
            .iter()
            .filter_map(|(&id, contract)| {
                (!matches!(
                    reader.types[contract.row_type.0 as usize],
                    TypeDef::Row { .. }
                ) && self
                    .selected
                    .as_ref()
                    .is_none_or(|members| members.queries.contains(&id)))
                .then_some((id, contract))
            })
    }
}

impl Declaration<'_> {
    /// Match a stored occurrence against the provider's current or former
    /// name. A missing optional export has a value even without a source view.
    pub fn projection_name(
        &self,
        reader: &VerifiedPlan,
        required: &ContractField,
    ) -> HostResult<Option<String>> {
        let inner = match reader.types[required.ty.ty.0 as usize] {
            TypeDef::Optional { value } => Some(value),
            _ => None,
        };
        if inner.is_some_and(|ty| {
            matches!(
                reader.types[ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Writable { .. }
                }
            )
        }) {
            return Ok(None);
        }
        if let Some(output) = self
            .plan
            .interface
            .outputs
            .values()
            .find(|o| o.name.accepts(&required.name))
        {
            return Ok(Some(String::from_utf16(&output.name.current.to_utf16())?));
        }
        if required.ty.optional || inner.is_some() {
            return Ok(None);
        }
        Err("Missing required export".into())
    }

    /// Whether each column of a view has the name of the field that it holds. A
    /// `map` can give one field the name of another.
    fn names_columns(&self, view: ViewId, row: &StoredRow) -> bool {
        let Some(names) = self.lock.fields.get(&row.relation.0) else {
            return false;
        };
        let output = &self.plan.interface.outputs[&view];
        row.columns.iter().all(|column| {
            let field = output.fields.values().find(|f| f.field.0 == column.source);
            field.is_some_and(|field| {
                names.active.iter().any(|(name, &id)| {
                    id == column.target && Text::from(name.as_str()) == field.name.current
                })
            })
        })
    }

    /// Supply the query parameters of a direct instance input from its checked projections.
    /// `mark` is the label of the input. An argument is read without the handle,
    /// so it has that label already.
    pub fn input_arguments(
        &self,
        input: &str,
        id: Id,
        interface: InterfaceId,
        mark: &TimedLabel,
        labels: &mut LabelDictionary,
        world: &mut World,
    ) -> HostResult<BTreeMap<InputId, Datum>> {
        let mut members = Vec::new();
        for (&export, required) in &self.plan.interface.requires[&interface].outputs {
            let name = String::from_utf16(&required.name.current.to_utf16())?;
            let argument = self
                .lock
                .exports
                .active
                .get(&format!("member:{}.{}.{}", self.name, input, name));
            members.extend(argument.map(|&input| (InputId(input), export)));
        }
        supply_members(&self.plan, members, id, interface, mark, labels, world)
    }
}

/// Supplies the query parameters of the inputs that read exports of one instance
/// from its checked projections. `mark` is the label of the reference to it.
fn supply_members(
    plan: &VerifiedPlan<'_>,
    members: Vec<(InputId, ExportFieldId)>,
    id: Id,
    interface: InterfaceId,
    mark: &TimedLabel,
    labels: &mut LabelDictionary,
    world: &mut World,
) -> HostResult<BTreeMap<InputId, Datum>> {
    let mut arguments = BTreeMap::new();
    let mut missing = BTreeMap::new();
    let mut withheld = BTreeMap::new();
    for (input, export) in members {
        let required = &plan.interface.requires[&interface].outputs[&export];
        world.member_arrays.remove(&input);
        if let Some(source) = world.withheld.source(&(id, interface, Some(export))) {
            missing.insert(input, None);
            world.withheld.input(input, source);
            withheld.insert(input, source);
            continue;
        }
        let mut value = projected_member(world, id, interface, export);
        if let Some(value) = &mut value {
            let by = labels.observed(mark)?;
            value.label = labels.passed_on(&[&value.label], LedBy::Data(&by))?;
        }
        // A list that failed is the source of its rows too, so that a view
        // of them fails for the same reason.
        if plan.array_type(required).is_some()
            && value.as_ref().is_some_and(|value| {
                !matches!(*value.value, Value::Reason(reason) if reason != UnavailableReason::Error)
            })
        {
            world.member_arrays.insert(
                input,
                ArraySource::Member(
                    id,
                    interface,
                    export,
                    mark.clone(),
                ),
            );
        }
        match value {
            Some(value) if !matches!(*value.value, Value::Reason(_)) => {
                let ty = plan.inputs[&input].ty;
                // An optional instance makes the input for a field that its
                // contract requires optional.
                let value = match required.ty.optional {
                    true => value,
                    false => with_presence(plan, ty, value),
                };
                arguments.insert(input, value);
            }
            reason => {
                missing.insert(input, reason);
            }
        }
    }
    for (&q, query) in &plan.queries {
        for param in &query.parameters {
            if let ParameterSource::Input { input } = param.source {
                let key = (q, param.id);
                match (arguments.get(&input), missing.get(&input)) {
                    (Some(value), _) | (None, Some(Some(value))) => {
                        world.query_parameters.insert(key, value.clone());
                    }
                    (None, Some(None)) => {
                        world.query_parameters.remove(&key);
                        if let Some(&source) = withheld.get(&input) {
                            world.withheld.parameter(key, source);
                        }
                    }
                    (None, None) => {}
                }
            }
        }
    }
    Ok(arguments)
}

/// The lists that a plan reads from an instance that can be absent, each with the
/// input that names the instance.
fn optional_lists(plan: &ExecutablePlan) -> impl Iterator<Item = (InputId, InputId)> + '_ {
    let members = plan.interface.member_inputs.iter();
    members.filter_map(|(&list, member)| {
        let ty = plan.inputs[&member.instance].ty;
        matches!(plan.types[ty.0 as usize], TypeDef::Optional { .. })
            .then_some((list, member.instance))
    })
}

/// Whether a plan reads a list of an instance that can be absent.
pub(crate) fn lists_absent(plan: &ExecutablePlan) -> bool {
    optional_lists(plan).next().is_some()
}

/// Supplies the lists of instances that are absent: `undefined`, with the label
/// of the field, because its absence tells as much as its value. A reference that
/// this person may not read counts as absent. An empty field keeps the label with
/// which it was emptied, so the two cannot be told apart.
pub(crate) fn absent_lists(
    plan: &ExecutablePlan,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
    world: &mut World,
) -> HostResult<BTreeMap<InputId, Datum>> {
    let mut arguments = BTreeMap::new();
    for (list, instance) in optional_lists(plan) {
        let Some((key, field)) = world.inputs.get(&instance).cloned() else {
            continue;
        };
        let label = match checked(world.stored_label(&key, field, labels))? {
            Some(label) => Some(label),
            None => checked(world.place_label(&key, field, labels))?,
        };
        let Some(label) = label else {
            continue;
        };
        let named = world.rows[&key].fields.get(&field);
        let named = named.is_some_and(|datum| !matches!(*datum.value, Value::Undefined));
        if named && labels.can_access_id(clearance, &label)? {
            continue;
        }
        let value = Datum::new(Value::Undefined, label);
        let source = ArraySource::Capture(key.id, value.clone());
        world.member_arrays.insert(list, source);
        for (&query, def) in &plan.queries {
            for param in &def.parameters {
                if param.source == (ParameterSource::Input { input: list }) {
                    let key = (query, param.id);
                    world.query_parameters.insert(key, value.clone());
                }
            }
        }
        arguments.insert(list, value);
    }
    Ok(arguments)
}

/// Supplies the lists of the instances that optional fields name. A field can get
/// its instance after the page was created, and then no binding leads there. A
/// list that has no projection is unavailable (VIEW-80).
pub(crate) fn named_lists(
    plan: &VerifiedPlan<'_>,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
    world: &mut World,
) -> HostResult<BTreeMap<InputId, Datum>> {
    let mut lists = BTreeMap::<_, Vec<_>>::new();
    for (list, instance) in optional_lists(plan) {
        let export = plan.interface.member_inputs[&list].export;
        lists.entry(instance).or_default().push((list, export));
    }
    let mut arguments = BTreeMap::new();
    for (instance, members) in lists {
        let slot = &plan.inputs[&instance];
        let interface = commonfabric_core_exec::space_instance::instance_interface(plan, slot);
        let interface = interface.ok_or("Missing instance interface")?;
        let Some((key, field)) = world.inputs.get(&instance).cloned() else {
            continue;
        };
        let named = world.rows.get(&key).and_then(|row| row.fields.get(&field));
        let Some(Value::Reference(Reference::Handle(id))) = named.map(|datum| &*datum.value) else {
            continue;
        };
        let id = *id;
        let Some(mark) = checked(world.stored_label(&key, field, labels))? else {
            continue;
        };
        if !labels.can_access_id(clearance, &mark)? {
            continue;
        }
        let unread = members.iter().filter(|(_, export)| {
            let slot = (id, interface, Some(*export));
            world.withheld.source(&slot).is_none()
                && projected_member(world, id, interface, *export).is_none()
        });
        let unread: BTreeSet<_> = unread.map(|&(list, _)| list).collect();
        arguments.extend(supply_members(
            plan, members, id, interface, &mark, labels, world,
        )?);
        let reason = Datum::new(Value::Reason(UnavailableReason::Refused), mark);
        for (&query, def) in &plan.queries {
            for param in &def.parameters {
                if let ParameterSource::Input { input } = param.source
                    && unread.contains(&input)
                {
                    let key = (query, param.id);
                    world.query_parameters.insert(key, reason.clone());
                }
            }
        }
    }
    Ok(arguments)
}

/// The argument for an input that reads one projected member. VIEW-80 has a
/// computation of a withheld member read the reason, with its label (VIEW-83),
/// in place of the value. An array read only through its window has neither.
pub(crate) fn projected_member(
    world: &World,
    handle: Id,
    interface: InterfaceId,
    export: ExportFieldId,
) -> Option<Datum> {
    let slot = (handle, interface, Some(export));
    world.member_values.get(&slot).cloned().or_else(|| {
        let mark = world.member_unavailable.get(&slot)?;
        let reason = mark.reason().unwrap_or(UnavailableReason::Refused);
        Some(Datum::new(Value::Reason(reason), mark.label.clone()))
    })
}

/// A page can be retained only when no query sources remain.
pub(crate) fn remove_windows(
    world: &mut World,
    key: (Id, InterfaceId),
    fields: impl IntoIterator<Item = ExportFieldId>,
) {
    let Some(sources) = world.member_queries.get_mut(&key) else {
        return;
    };
    for field in fields {
        sources.remove(&Member::Window(field));
    }
    if sources.is_empty() {
        world.member_queries.remove(&key);
    }
}

/// Records a member that its provider failed to compute. The reader learns
/// only that the member is unavailable.
fn report_export(decl: &Declaration, view: ViewId, limit: bool) {
    let variant = if limit {
        commonfabric_core_exec::Refusal::Limit
    } else {
        commonfabric_core_exec::Refusal::InvalidInput
    };
    let failure = diagnostics::Failure::new("export", variant);
    diagnostics::report(
        Some(decl.plan.hash()),
        Some(view),
        "composition",
        "export",
        &failure,
    );
}

impl Frame {
    /// Projects the verified provider under the current reader's clearance.
    /// An event has a handle but no stored occurrence to bind it to yet.
    #[allow(clippy::too_many_arguments)]
    pub fn project_reference(
        &self,
        reader: &VerifiedPlan,
        site: ReferenceSite,
        provider: &Declaration,
        source_plan: impl FnOnce() -> std::rc::Rc<dyn commonfabric_core_exec::eval::member::SourcePlan>,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        mut source_labels: Option<(&mut LabelDictionary, RowOrigin)>,
        world: &mut World,
        session: &Session,
    ) -> HostResult<()> {
        if self.hash != provider.plan.hash() {
            return Err("Mismatched instance".into());
        }
        let key = (site.handle, site.interface);
        if site.selected.is_none() {
            world.member_queries.remove(&key);
        }
        let mut queries = Vec::new();
        let mut missing = Vec::new();
        for (id, contract) in site.methods(reader) {
            if reader.member_query(contract, &provider.plan).is_some() {
                queries.push(Member::Method(id));
            } else {
                diagnostics::ungiven(reader.hash(), self.hash, Member::Method(id));
                missing.push(id);
            }
        }
        for (id, field) in site.windows(reader) {
            // A source cannot give the reader rows, so a list of them is read whole.
            if reader.can_read_window(field, &provider.plan) {
                queries.push(Member::Window(id));
            }
        }
        let direct = site.path == Label::default();
        let audience = passed_on(labels, &site.audience, site.path.clone())?;
        let mut counters = EvalCounters::default();
        Self::project_exports(
            reader,
            site,
            &provider.plan,
            &self.actor.principal,
            true,
            labels,
            world,
            session,
            |name, _, shape, world, labels| {
                if let Some((source, origin)) = source_labels.as_mut() {
                    let export =
                        self.export_member(provider, identity, source, name, shape, &mut counters)?;
                    let reader = match origin {
                        RowOrigin::Here => Some(world),
                        RowOrigin::Elsewhere(_) => None,
                    };
                    let export = self.with_rows(provider, export, identity, reader, source)?;
                    transfer_export(export, *origin, source, labels, &audience)
                } else {
                    let export =
                        self.export_member(provider, identity, labels, name, shape, &mut counters)?;
                    let export = self.with_rows(provider, export, identity, Some(world), labels)?;
                    Ok(export.map(|p| Exported {
                        value: p.datum,
                        rows: p.rows,
                        plain: false,
                    }))
                }
            },
        )?;
        if !missing.is_empty() {
            let sources = world.member_queries.entry(key).or_default();
            for id in missing {
                let reason = Value::Reason(UnavailableReason::Error);
                let reason = Datum::new(reason, audience.clone());
                sources.insert(Member::Method(id), Err(reason));
            }
        }
        if !queries.is_empty() {
            let plan = source_plan();
            if plan.plan().hash() != self.hash {
                return Err("Mismatched query source".into());
            }
            let source = std::rc::Rc::new(commonfabric_core_exec::eval::member::QuerySource::new(
                plan,
                self.world.clone(),
                self.session.clone(),
                source_labels.map(|(source, _)| std::mem::take(source)),
                audience,
                direct,
            ));
            let sources = world.member_queries.entry(key).or_default();
            for id in queries {
                sources.insert(id, Ok(source.clone()));
            }
        }
        Ok(())
    }

    /// Applies the same interface, occurrence and clearance checks to live
    /// and cached exports. Each lookup returns a value in the reader's
    /// dictionary, or why the reader gets none. `sourced` says that window
    /// reads ask the provider, so an array read only that way is not copied.
    ///
    /// Either plan can have changed since the reader stored the reference. A
    /// field that the provider does not give is unavailable, and the others keep
    /// their values (VIEW-79).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn project_exports(
        reader: &VerifiedPlan,
        site: ReferenceSite,
        provider: &VerifiedPlan,
        principal: &str,
        sourced: bool,
        labels: &mut LabelDictionary,
        world: &mut World,
        session: &Session,
        mut lookup: impl FnMut(
            &str,
            &FieldType,
            Option<&MemberResult>,
            &World,
            &mut LabelDictionary,
        ) -> HostResult<MemberOutcome<Exported>>,
    ) -> HostResult<()> {
        let ReferenceSite {
            selected,
            handle,
            interface,
            access,
            audience: known,
            path,
        } = site;
        let direct = path == Label::default();
        let audience = passed_on(labels, &known, path)?;
        // An instance that passes on the values of others does not declare them. The
        // reader may not be allowed to see where they come from.
        let missing = |audience: &TimedLabel| match provider.interface.delegate {
            Some(_) => Unreadable::Refused(audience.clone()),
            None => Unreadable::Missing(audience.clone()),
        };
        let mut projected = Vec::new();
        let mut received = Vec::new();
        let mut windows = Vec::new();
        for (&field, required) in &reader.interface.requires[&interface].outputs {
            if selected
                .as_ref()
                .is_some_and(|fields| !fields.fields.contains(&field))
            {
                continue;
            }
            let slot = (handle, interface, Some(field));
            let fits = reader.gives_field(required, provider);
            if fits
                && sourced
                && reader.window_only(interface, field)
                && reader.can_read_window(required, provider)
            {
                windows.push(slot);
                continue;
            }
            let optional_inner = match reader.types[required.ty.ty.0 as usize] {
                TypeDef::Optional { value } => Some(value),
                _ => None,
            };
            let is_optional = required.ty.optional || optional_inner.is_some();
            let mut plain = false;
            let mut lookup = |name: &str,
                              ty: &FieldType,
                              shape: Option<&MemberResult>,
                              labels: &mut LabelDictionary|
             -> HostResult<MemberOutcome<Datum>> {
                Ok(lookup(name, ty, shape, &*world, labels)?.map(|export| {
                    plain = export.plain && direct;
                    received.push(export.rows);
                    export.value
                }))
            };
            // A read does not grant a writable endpoint; an optional setter
            // stays absent until the host supplies a grant.
            if optional_inner.is_some_and(|inner| {
                matches!(
                    reader.types[inner.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Writable { .. }
                    }
                )
            }) {
                projected.push((
                    slot,
                    false,
                    Ok(Datum::new(Value::Undefined, audience.clone())),
                ));
                continue;
            }
            let output = provider
                .interface
                .outputs
                .iter()
                .find(|(_, out)| out.name.accepts(&required.name));
            let value = if !fits {
                diagnostics::ungiven(reader.hash(), provider.hash(), Member::Window(field));
                Err(missing(&audience))
            } else if let Some((view, output)) = output {
                let column = output
                    .fields
                    .values()
                    .find(|f| f.name.accepts(&required.name));
                let matched = column.filter(|c| {
                    reader.accepts_export(required.ty.ty, provider, c.ty.ty)
                        || optional_inner
                            .is_some_and(|inner| reader.accepts_export(inner, provider, c.ty.ty))
                });
                if let Some(shape) = reader.field_result(required, provider) {
                    let name = String::from_utf16(&output.name.current.to_utf16())?;
                    lookup(&name, &required.ty, Some(&shape), labels)?
                } else if let Some(column) = matched
                    && reader.array_type(required).is_none()
                    && !provider.interface.sequences.contains(view)
                {
                    let wrap_some = optional_inner.is_some()
                        && !matches!(
                            provider.types[column.ty.ty.0 as usize],
                            TypeDef::Optional { .. }
                        );
                    let name = String::from_utf16(&output.name.current.to_utf16())?;
                    let datum = lookup(&name, &column.ty, None, labels)?;
                    datum.map(|d| {
                        if wrap_some
                            && !matches!(
                                *d.value,
                                Value::Undefined | Value::Some(_) | Value::Reason(_)
                            )
                        {
                            let l = d.label.clone();
                            Datum::new(Value::Some(d), l)
                        } else {
                            d
                        }
                    })
                } else {
                    // The instance has a value of another type, so an optional field
                    // is not absent.
                    Err(missing(&audience))
                }
            } else if is_optional {
                Ok(Datum::new(Value::Undefined, audience.clone()))
            } else {
                return Err("Missing required export".into());
            };
            let value = match value {
                Ok(datum)
                    if !commonfabric_core_exec::cfc::readable(
                        &datum,
                        session.clearance(),
                        labels,
                    )? =>
                {
                    Err(Unreadable::Refused(audience.clone()))
                }
                Err(Unreadable::Refused(reason)) => {
                    Err(Unreadable::Refused(labels.join_ids(&audience, &reason)?))
                }
                Err(Unreadable::Syncing(reason)) => {
                    Err(Unreadable::Syncing(labels.join_ids(&audience, &reason)?))
                }
                Err(Unreadable::Missing(reason)) => {
                    Err(Unreadable::Missing(labels.join_ids(&audience, &reason)?))
                }
                value => value,
            };
            projected.push((slot, plain, value));
        }
        // A later field can still fail to compute. Install nothing until all fields
        // have been read.
        world
            .instance_roles
            .insert(handle, (principal.into(), access.role(), known));
        if selected.is_none() {
            Self::project_view(
                world,
                handle,
                interface,
                &audience,
                Some(crate::http::web_view(provider).is_some()),
            );
        }
        // A selected export can have a window from an earlier projection.
        // Only a window that fits the current provider may supply a later read.
        remove_windows(
            world,
            (handle, interface),
            projected.iter().filter_map(|(slot, _, _)| slot.2),
        );
        for rows in received {
            checked(member::receive(world, session, handle, rows, labels))?;
        }
        for slot in windows {
            world.member_values.remove(&slot);
            world.member_unavailable.remove(&slot);
            world.plain_members.remove(&slot);
        }
        for (slot, plain, value) in projected {
            if plain {
                world.plain_members.insert(slot);
            } else {
                world.plain_members.remove(&slot);
            }
            match value {
                Ok(mut value) => {
                    let status = unavailable(Some(&value), &audience, labels)?;
                    let by = labels.observed(&audience)?;
                    value.label = labels.passed_on(&[&value.label], LedBy::Data(&by))?;
                    world.member_unavailable.insert(slot, status);
                    world.member_values.insert(slot, value);
                }
                Err(Unreadable::Refused(reason)) => {
                    let missing = Datum::new(Value::Bool(true), reason);
                    world.member_unavailable.insert(slot, missing);
                    world.member_values.remove(&slot);
                }
                Err(Unreadable::Syncing(reason)) => {
                    let missing = Datum::new(Value::Reason(UnavailableReason::Syncing), reason);
                    world.member_unavailable.insert(slot, missing);
                    world.member_values.remove(&slot);
                }
                Err(Unreadable::Missing(reason)) => {
                    let missing = Datum::new(Value::Reason(UnavailableReason::Error), reason);
                    world.member_unavailable.insert(slot, missing);
                    world.member_values.remove(&slot);
                }
                Err(Unreadable::Withheld(source)) => {
                    world.member_unavailable.remove(&slot);
                    world.member_values.remove(&slot);
                    world.withheld.member(slot, source);
                }
            }
        }
        Ok(())
    }

    /// Resolve the mount independently of the owners of the scalar fields.
    pub(crate) fn project_view(
        world: &mut World,
        handle: Id,
        interface: InterfaceId,
        label: &TimedLabel,
        available: Option<bool>,
    ) {
        let view = (handle, interface, None);
        let flag = |b| Datum::new(Value::Bool(b), label.clone());
        world
            .member_unavailable
            .insert(view, flag(available.is_none()));
        let Some(present) = available else {
            world.member_values.remove(&view);
            return;
        };
        let value = if present {
            Value::Some(flag(true))
        } else {
            Value::Undefined
        };
        world
            .member_values
            .insert(view, Datum::new(value, label.clone()));
    }

    pub fn export(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        name: &str,
        counters: &mut EvalCounters,
    ) -> HostResult<Projection> {
        self.export_member(decl, identity, labels, name, None, counters)?
            .map_err(|_| "Unavailable export".into())
    }

    /// Computes an export, unless this frame has read a withheld member. An
    /// evaluation can keep results for later exports, so such a read withholds
    /// every export that follows it. It also explains any failure.
    pub fn export_member(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        name: &str,
        shape: Option<&MemberResult>,
        counters: &mut EvalCounters,
    ) -> HostResult<MemberOutcome<Projection>> {
        let outcome = self.compute_member(decl, identity, labels, name, shape, counters);
        if let Some(source) = self.world.withheld.read() {
            return Ok(Err(Unreadable::Withheld(source)));
        }
        let reason = match outcome? {
            Err(Unreadable::Refused(reason)) => reason,
            outcome => return Ok(outcome),
        };
        // Values that the reader may read can have decided the refusal, so its label
        // covers them too (VIEW-83). Recording the labels of a computation doubles
        // its cost, so only a refused one runs again for them.
        let counters = &mut EvalCounters::default();
        let (again, trace) = labels
            .traced(|labels| self.compute_member(decl, identity, labels, name, shape, counters));
        let _ = again?;
        let decided = labels.met(&trace, self.session.clearance())?;
        let reason = labels.join_ids(&reason, &decided)?;
        Ok(Err(Unreadable::Refused(reason)))
    }

    /// Adds the rows that an export names. A reader in this space can already
    /// hold some of them. A reader in another space needs them all.
    pub(crate) fn with_rows(
        &self,
        decl: &Declaration,
        export: MemberOutcome<Projection>,
        identity: &SpaceIdentity,
        reader: Option<&World>,
        labels: &mut LabelDictionary,
    ) -> HostResult<MemberOutcome<Projection>> {
        let mut export = match export {
            Ok(export) => export,
            withheld => return Ok(withheld),
        };
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            &decl.plan,
            &self.world,
            &self.session,
            identity,
            &bindings,
            &authority,
        );
        let held = |key: &RowKey| reader.is_some_and(|world| world.rows.contains_key(key));
        match member::carry(
            &evaluator,
            &export.datum,
            &mut export.rows,
            held,
            labels,
            &mut export.remaining,
        ) {
            Err(FailedRead {
                refusal: commonfabric_core_exec::Refusal::Limit,
                label,
            }) => {
                report_export(decl, export.view, true);
                let label = checked(label)?.ok_or("Unlabeled export failure")?;
                let reason = Datum::new(Value::Reason(UnavailableReason::Error), label);
                return self.projection(export.view, reason, labels);
            }
            other => checked(other.map_err(|failed| failed.refusal))?,
        }
        Ok(Ok(export))
    }

    /// Resolve both representations of an array in the provider's dictionary,
    /// and select the fields of a record that the reader names.
    /// A provider that cannot compute the member withholds only that member.
    /// A failed translation must abort the read before anything can be cached.
    fn compute_member(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        name: &str,
        shape: Option<&MemberResult>,
        counters: &mut EvalCounters,
    ) -> HostResult<MemberOutcome<Projection>> {
        let view = if let Some(shape) = shape {
            shape.view
        } else {
            decl.output(name)?
        };
        if self.hash != decl.plan.hash() {
            return Err("Plan changed".into());
        }
        if let Some(shape) = shape
            && let Translation::Row(row) = &shape.value
            && !decl.names_columns(view, row)
        {
            return Ok(Err(Unreadable::Refused(labels.public())));
        }
        counters.take_failure_or_bound();
        let output = match Evaluator::new(
            &decl.plan,
            &self.world,
            &self.session,
            identity,
            &Default::default(),
            &Default::default(),
        )
        .available_query(
            decl.plan.views[&view].query,
            &[],
            labels,
            16_777_216,
            counters,
        ) {
            Ok(output) => output,
            Err(unavailable) => {
                if let Reason::Error { kind, .. } = &unavailable.reason {
                    report_export(decl, view, kind == "Limit");
                }
                // The label says what the failure of the whole view depends on.
                let Some(mut datum) = counters.take_failure_or_bound() else {
                    return Ok(Err(Unreadable::Refused(unavailable.label)));
                };
                if let LabelExpr::Declared { policy } = decl.plan.views[&view].label {
                    let floor = self.world.policies.get(&policy);
                    let floor = floor.ok_or("Missing export policy")?;
                    datum.label = labels.passed_on(&[&datum.label], LedBy::Declared(floor))?;
                }
                return self.projection(view, datum, labels);
            }
        };
        let floor = match decl.plan.views[&view].label {
            LabelExpr::Declared { policy } => Some(
                self.world
                    .policies
                    .get(&policy)
                    .ok_or("Missing export policy")?,
            ),
            _ => None,
        };
        if let Some(shape) = shape
            && (shape.sequence || shape.wrap || !shape.value.direct())
        {
            let mut remaining = EXPORT_FUEL;
            let (datum, rows) = match member::result(shape, &output, floor, labels, &mut remaining)
            {
                // A reason stands for an export with too many values. What was
                // counted decided that, so the reason has its label.
                Err(FailedRead {
                    refusal: commonfabric_core_exec::Refusal::Limit,
                    label,
                }) => {
                    report_export(decl, view, true);
                    let label = checked(label)?.ok_or("Unlabeled export failure")?;
                    let reason = Datum::new(Value::Reason(UnavailableReason::Error), label);
                    (reason, Rows::new())
                }
                value => checked(value.map_err(|failed| failed.refusal))?,
            };
            let export = self.projection(view, datum, labels)?;
            return Ok(export.map(|export| Projection {
                rows,
                remaining,
                ..export
            }));
        }
        let [row] = output.rows.as_slice() else {
            return Err("Expected singleton export".into());
        };
        let column = decl.plan.interface.outputs[&view]
            .fields
            .values()
            .find(|f| {
                shape.map_or_else(
                    || f.name.current == Text::from(name),
                    |s| s.column == Some(f.field),
                )
            })
            .ok_or("Unknown export")?;
        let mut datum = checked(row.field(column.field))?.clone();
        // The reader gets the value whole, so it keeps its integrity (LABEL-116).
        let mut by = labels.observed(&row.record.label)?;
        labels.depend(&mut by, &output.existence)?;
        datum.label = labels.passed_on(&[&datum.label], LedBy::Data(&by))?;
        if let Some(floor) = floor {
            datum.label = labels.passed_on(&[&datum.label], LedBy::Declared(floor))?;
        }
        self.projection(view, datum, labels)
    }

    fn projection(
        &self,
        view: ViewId,
        datum: Datum,
        labels: &mut LabelDictionary,
    ) -> HostResult<MemberOutcome<Projection>> {
        if !commonfabric_core_exec::cfc::readable(&datum, self.session.clearance(), labels)? {
            return Ok(Err(Unreadable::Refused(labels.public())));
        }
        Ok(Ok(Projection {
            view,
            datum,
            rows: Rows::new(),
            remaining: EXPORT_FUEL,
            provider: self.hash,
            instance: self.instance,
            occurrence: self.instance,
        }))
    }

    /// A declared confidential creation channel protects both the new instance and its send.
    pub fn creation_channel(
        &mut self,
        decl: &Declaration,
        handler: HandlerId,
    ) -> HostResult<TimedLabel> {
        if self.hash != decl.plan.hash() {
            return Err("Plan changed".into());
        }
        let floors = decl
            .plan
            .interface
            .event_floors
            .get(&handler)
            .ok_or("Missing protected event")?;
        let [policy] = floors.values().copied().collect::<Vec<_>>()[..] else {
            return Err("Ambiguous channel".into());
        };
        let ceiling = self.world.policies[&policy].clone();
        let effects = &decl.plan.handlers[&handler].effects;
        for &site in &effects.creates_instances {
            self.world
                .destinations
                .get_mut(&Destination::Instance(site))
                .ok_or("Missing instance channel")?
                .ceiling = ceiling.clone();
        }
        for target in &effects.sends {
            let EventTarget::Member { interface, verb } = *target else {
                return Err("Unsupported delivery".into());
            };
            self.world
                .destinations
                .get_mut(&Destination::Member(interface, verb))
                .ok_or("Missing delivery channel")?
                .ceiling = ceiling.clone();
        }
        Ok(ceiling)
    }

    /// Admits a protected append only on a relation that partitions its listings.
    pub fn protect_occurrence(
        &mut self,
        d: &Declaration,
        relation: RelationId,
        audience: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> HostResult<()> {
        if self.hash != d.plan.hash()
            || !d.plan.interface.listing_relations.contains(&relation)
            || !labels.can_access_id(self.session.clearance(), audience)?
        {
            return Err("Not a private listing".into());
        }
        for (dest, policy) in &mut self.world.destinations {
            if matches!(dest,Destination::Membership(r)|Destination::Field(r,_) if *r==relation) {
                policy.ceiling = labels.join_ids(&policy.ceiling, audience)?;
            }
        }
        Ok(())
    }

    /// Installs a projected member after checking its exact occurrence and provider.
    pub fn project(
        &mut self,
        reader: &Declaration,
        key: &RowKey,
        via: FieldId,
        provider: &Declaration,
        projected: &Projection,
        labels: &mut LabelDictionary,
    ) -> HostResult<bool> {
        if self.hash != reader.plan.hash() || projected.provider != provider.plan.hash() {
            return Err("Unbound projection".into());
        }
        let row = self.world.rows.get(key).ok_or("Missing occurrence")?;
        let source = row.fields.get(&via).ok_or("Missing member")?;
        if *source.value != Value::Reference(Reference::Handle(projected.occurrence)) {
            return Err("Wrong provider".into());
        }
        // Each read adds the label of the handle, as in `ReferenceSite`.
        let (interface, field) = contract(reader, key.relation, via, provider, projected.view)?;
        let readable = commonfabric_core_exec::cfc::readable(
            &projected.datum,
            self.session.clearance(),
            labels,
        )?;
        let slot = (projected.occurrence, interface, Some(field));
        let value = readable.then_some(&projected.datum);
        let status = unavailable(value, &labels.public(), labels)?;
        self.world.member_unavailable.insert(slot, status);
        if readable {
            self.world
                .member_values
                .insert(slot, projected.datum.clone());
        } else {
            self.world.member_values.remove(&slot);
        }
        Ok(readable)
    }

    /// Resolves a latest-N listing at the verified slice, after existence filtering.
    /// A verified listing asks to skip withheld values. The provider must
    /// also allow each omission, including one for missing evidence.
    /// `resolve` gives nothing for an instance whose value is unavailable.
    pub fn listing<'a>(
        &mut self,
        reader: &Declaration,
        query: QueryId,
        via: FieldId,
        labels: &mut LabelDictionary,
        audit: &mut Audit<'_>,
        mut resolve: impl FnMut(Id) -> HostResult<Option<(&'a Declaration<'a>, &'a Projection)>>,
    ) -> HostResult<()> {
        let plan = &reader.plan;
        let node = plan
            .interface
            .listing_reads
            .get(&query)
            .ok_or("Unbound listing")?;
        let nodes = &plan.queries[&query].nodes;
        let Operator::Window { spec, from } = &nodes[node.0 as usize].operator else {
            return Err("Missing listing window".into());
        };
        let Operator::Scan { relation } = nodes[from.node.0 as usize].operator else {
            return Err("Missing listing relation".into());
        };
        let Some(QueryArgument::Constant { id }) = spec.offset else {
            return Err("Unbounded listing".into());
        };
        let Constant::Value {
            value: Literal::Number { value },
            ..
        } = plan.constants[id.0 as usize]
        else {
            return Err("Missing width".into());
        };
        let width = -f64::from_bits(value.bits());
        if !(1.0..=65536.0).contains(&width)
            || width.fract() != 0.0
            || spec.direction != Direction::Ascending
        {
            return Err("Unsupported listing order".into());
        }
        let policies = commonfabric_core_exec::eval::composition::map_floors(plan, query);
        let mut keys = self
            .world
            .row_order
            .iter()
            .filter(|(key, _)| key.relation == relation)
            .map(|(key, (order, _))| (*order, key.clone()))
            .collect::<Vec<_>>();
        keys.sort();
        for (_, key) in keys.into_iter().rev().take(width as usize) {
            let source = self.world.rows[&key]
                .fields
                .get(&via)
                .ok_or("Missing member")?;
            let Value::Reference(Reference::Handle(id)) = *source.value else {
                return Err("Expected member".into());
            };
            // The row stays. Its field is already marked as unavailable.
            let Some((provider, projected)) = resolve(id)? else {
                continue;
            };
            let readable = self.project(reader, &key, via, provider, projected, labels)?;
            // A refused field withholds its row. Other reasons stay with the
            // row and have no value to check for evidence (VIEW-79, VIEW-82).
            let reason = projected.datum.reason();
            let mut withheld = !readable || reason == Some(UnavailableReason::Refused);
            for policy in policies.iter().filter(|_| reason.is_none()) {
                let floor = self
                    .world
                    .integrity
                    .get(policy)
                    .ok_or("Missing integrity requirement")?;
                withheld |= !labels.satisfies_integrity_id(floor, &projected.datum.label)?;
            }
            if withheld {
                let omission = ListingOmission::authorized(&provider.plan, projected.view)
                    .ok_or("Strict provider")?;
                audit(query, &key, omission.source())?;
                self.world.listing_omissions.insert((query, key), omission);
            }
        }
        Ok(())
    }

    /// A successful send used for an append cannot depend on the rest of the list.
    pub fn append(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        handler: HandlerId,
        event: Datum,
        ingress: u64,
    ) -> HostResult<Staged> {
        let effects = &decl
            .plan
            .handlers
            .get(&handler)
            .ok_or("Missing append")?
            .effects;
        if !effects.reads.relations.is_empty()
            || !effects.reads.queries.is_empty()
            || effects.creates.len() != 1
        {
            return Err("Not an independent append".into());
        }
        let mut run = self.run(decl, identity, labels, handler, event, ingress)?;
        if run.changes.len() != 1 || !matches!(run.changes[0].change, Change::Create(..)) {
            return Err("Expected one append".into());
        }
        Ok(run.changes.pop().unwrap())
    }
}

/// Whether a reader finds an export unavailable. `value` is absent if the
/// reader may not read it. The computation of a value that the reader may read
/// could have failed or not, so either answer has the label of the value.
pub(crate) fn unavailable(
    value: Option<&Datum>,
    label: &TimedLabel,
    labels: &mut LabelDictionary,
) -> HostResult<Datum> {
    let mut label = label.clone();
    if let Some(value) = value {
        let read = value.joined_label(labels)?;
        label = labels.join_ids(&label, &read)?;
    }
    let available = value.is_some_and(|value| value.reason().is_none());
    Ok(Datum::new(Value::Bool(!available), label))
}

pub type Audit<'a> = dyn FnMut(QueryId, &RowKey, (PlanHash, ViewId)) -> HostResult<()> + 'a;

fn contract(
    reader: &Declaration,
    relation: RelationId,
    via: FieldId,
    provider: &Declaration,
    view: ViewId,
) -> HostResult<(InterfaceId, ExportFieldId)> {
    let ty = reader.plan.relations[&relation].fields[&via].ty.ty;
    let TypeDef::Reference {
        kind: RefKind::Instance { interface },
    } = reader.plan.types[ty.0 as usize]
    else {
        return Err("Expected instance".into());
    };
    let export = provider
        .plan
        .interface
        .outputs
        .get(&view)
        .ok_or("Missing export")?;
    let (&field, expected) = reader
        .plan
        .interface
        .requires
        .get(&interface)
        .and_then(|c| c.outputs.iter().find(|(_, v)| export.name.accepts(&v.name)))
        .ok_or("Missing member contract")?;
    if reader
        .plan
        .field_result(expected, &provider.plan)
        .is_some_and(|shape| shape.view == view)
    {
        return Ok((interface, field));
    }
    if reader.plan.array_type(expected).is_some()
        || provider.plan.interface.sequences.contains(&view)
    {
        return Err("Mismatched array projection".into());
    }
    let supplied = export
        .fields
        .values()
        .find(|v| v.name.accepts(&expected.name))
        .ok_or("Missing export field")?;
    if !reader
        .plan
        .accepts_export(expected.ty.ty, &provider.plan, supplied.ty.ty)
    {
        return Err("Mismatched export".into());
    }
    Ok((interface, field))
}

impl Frame {
    /// Supplies a bound singleton projection to query parameters without copying it into storage.
    pub fn bind_export(
        &mut self,
        reader: &Declaration,
        input: &str,
        provider: &Declaration,
        projection: &Projection,
    ) -> HostResult<()> {
        let (key, column) = self
            .world
            .inputs
            .get(&reader.input(input)?)
            .ok_or("Unbound provider")?;
        if self.hash != reader.plan.hash()
            || provider.plan.hash() != projection.provider
            || *self.world.rows[key].fields[column].value
                != Value::Reference(Reference::Handle(projection.instance))
        {
            return Err("Wrong provider".into());
        }
        let name = String::from_utf16(
            &provider.plan.interface.outputs[&projection.view]
                .name
                .current
                .to_utf16(),
        )?;
        let id = InputId(
            *reader
                .lock
                .exports
                .active
                .get(&format!("member:{}.{}.{name}", reader.name, input))
                .ok_or("Missing member input")?,
        );
        let ty = reader
            .plan
            .inputs
            .get(&id)
            .ok_or("Unknown member input")?
            .ty;
        let export = &provider.plan.interface.outputs[&projection.view];
        if !export.fields.values().any(|field| {
            field.name.current == export.name.current
                && reader.plan.accepts_export(ty, &provider.plan, field.ty.ty)
        }) {
            return Err("Incompatible projection".into());
        }
        self.arguments.insert(id, projection.datum.clone());
        for (&q, query) in &reader.plan.queries {
            for param in &query.parameters {
                if matches!(param.source,ParameterSource::Input{input} if input==id) {
                    self.world
                        .query_parameters
                        .insert((q, param.id), projection.datum.clone());
                }
            }
        }
        Ok(())
    }
}

impl Frame {
    /// Follows a sparse read override on this disposable projection only. The
    /// original stored column remains the source for every other occurrence.
    pub fn redirected(
        mut self,
        reader: &Declaration,
        name: &str,
        link: &commonfabric_core_store::instances::Link,
        source: (&Declaration, &Frame, &Projection),
        classes: &BTreeMap<u32, TimedLabel>,
        labels: &mut LabelDictionary,
    ) -> HostResult<Self> {
        let (provider, frame, projection) = source;
        if self.hash != reader.plan.hash()
            || frame.hash != provider.plan.hash()
            || projection.provider != frame.hash
            || frame.instance != projection.instance
            || frame.actor != self.actor
            || link.writable
        {
            return Err("Wrong redirect source".into());
        }
        let reference = checked(commonfabric_core_exec::instances::field_reference(
            link,
            frame.instance,
            classes,
            None,
            labels,
        ))?;
        let Value::Reference(Reference::Field { row, field, .. }) = &*reference.value else {
            return Err("Expected field".into());
        };
        let supplied = provider.plan.interface.outputs[&projection.view]
            .fields
            .values()
            .next()
            .ok_or("Missing field")?;
        let input = commonfabric_core_exec::eval::composition::direct(
            &provider.plan,
            projection.view,
            supplied.field,
        )
        .ok_or("Unbound source")?;
        if frame.world.inputs.get(&input) != Some(&(row.clone(), *field)) {
            return Err("Wrong redirect column".into());
        }
        let target = reader.input(name)?;
        if !reader.plan.accepts_export(
            reader.plan.inputs[&target].ty,
            &provider.plan,
            supplied.ty.ty,
        ) {
            return Err("Incompatible redirect".into());
        }
        let (key, column) = self.world.inputs.get(&target).ok_or("Missing target")?;
        let old = self
            .world
            .rows
            .get_mut(key)
            .and_then(|r| r.fields.get_mut(column))
            .ok_or("No stored value")?;
        let mut value = projection.datum.clone();
        let mut by = labels.observed(&reference.label)?;
        labels.depend(&mut by, &old.label)?;
        value.label = labels.passed_on(&[&value.label], LedBy::Data(&by))?;
        if !commonfabric_core_exec::cfc::readable(&value, self.session.clearance(), labels)? {
            return Err("Redirect unavailable".into());
        }
        *old = value;
        self.read_only = true;
        Ok(self)
    }
}

impl Frame {
    /// Reads exactly the requested fields of a verified record projection.
    pub fn select_fields(
        &self,
        provider: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        name: &str,
        fields: &[u32],
        reads: &mut Vec<InputId>,
    ) -> HostResult<Projection> {
        if self.hash != provider.plan.hash() {
            return Err("Wrong provider".into());
        }
        let view = provider.output(name)?;
        let output = provider.plan.interface.outputs[&view]
            .fields
            .values()
            .next()
            .ok_or("Missing field")?;
        let mapping =
            commonfabric_core_exec::eval::composition::nested(&provider.plan, view, output.field)
                .ok_or("Computed record")?;
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &provider.plan,
            &self.world,
            &self.session,
            identity,
            &bindings,
            &authority,
        );
        let mut record = BTreeMap::new();
        for &field in fields {
            let input = *mapping.get(&field).ok_or("Missing field")?;
            reads.push(input);
            let value = checked(eval.input(input, labels))?;
            if !commonfabric_core_exec::cfc::readable(&value, self.session.clearance(), labels)? {
                return Err("Withheld field".into());
            }
            let datum = match &*value.value {
                Value::Some(inner) => inner.clone(),
                _ => value,
            };
            record.insert(field, datum);
        }
        Ok(Projection {
            view,
            datum: Datum::new(Value::Record(record), labels.public()),
            rows: Rows::new(),
            remaining: EXPORT_FUEL,
            provider: self.hash,
            instance: self.instance,
            occurrence: self.instance,
        })
    }
}

impl Frame {
    /// Binds absent optional fields only when the provider has no such export.
    pub fn absent_exports(
        &mut self,
        reader: &Declaration,
        input: &str,
        provider: &Declaration,
        source: &Frame,
    ) -> HostResult<()> {
        let id = reader.input(input)?;
        let (row, field) = self.world.inputs.get(&id).ok_or("Missing member")?;
        let target = &self.world.rows[row].fields[field];
        if reader.plan.hash() != self.hash
            || provider.plan.hash() != source.hash
            || source.actor != self.actor
            || *target.value != Value::Reference(Reference::Handle(source.instance))
        {
            return Err("Wrong member".into());
        }
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = reader.plan.types[reader.plan.inputs[&id].ty.0 as usize]
        else {
            return Err("Expected member".into());
        };
        for (&key, output) in &reader.plan.interface.requires[&interface].outputs {
            if provider
                .plan
                .interface
                .outputs
                .values()
                .any(|o| o.name.accepts(&output.name))
            {
                continue;
            }
            let name = String::from_utf16(&output.name.current.to_utf16())?;
            let local = InputId(
                *reader
                    .lock
                    .exports
                    .active
                    .get(&format!("member:{}.{}.{name}", reader.name, input))
                    .ok_or("Missing member input")?,
            );
            if !matches!(
                reader.plan.types[reader.plan.inputs[&local].ty.0 as usize],
                TypeDef::Optional { .. }
            ) {
                return Err("Missing required export".into());
            }
            let value = Datum::new(Value::Undefined, target.label.clone());
            let slot = (source.instance, interface, Some(key));
            self.world
                .member_unavailable
                .insert(slot, Datum::new(Value::Bool(false), target.label.clone()));
            self.world.member_values.insert(slot, value.clone());
            self.arguments.insert(local, value);
        }
        Ok(())
    }
}

impl Frame {
    /// Resolves a read-only text field by exported name across independent
    /// locks. Neither a plain string nor the provider's writer can stand in.
    pub fn borrow_text(
        &mut self,
        reader: &Declaration,
        input: &str,
        provider: &Declaration,
        source: &Frame,
        labels: &mut LabelDictionary,
    ) -> HostResult<u64> {
        let id = reader.input(input)?;
        let (row, column) = self.world.inputs.get(&id).ok_or("Missing binding")?;
        let target = &self.world.rows[row].fields[column];
        if self.hash != reader.plan.hash()
            || source.hash != provider.plan.hash()
            || self.actor != source.actor
            || *target.value != Value::Reference(Reference::Handle(source.instance))
        {
            return Err("Wrong provider".into());
        }
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = reader.plan.types[reader.plan.inputs[&id].ty.0 as usize]
        else {
            return Err("Not an instance".into());
        };
        let contract = reader
            .plan
            .interface
            .text_contracts
            .get(&interface)
            .ok_or("Missing text permission")?;
        let [(&field, false)] = contract.iter().collect::<Vec<_>>()[..] else {
            return Err("Expected one read-only binding".into());
        };
        let expected = &reader.plan.interface.requires[&interface].outputs[&field];
        let name = String::from_utf16(&expected.name.current.to_utf16())?;
        let view = provider.output(&name)?;
        let bound = provider
            .plan
            .interface
            .text_exports
            .get(&view)
            .ok_or("No text binding")?;
        let address = source
            .world
            .inputs
            .get(bound)
            .ok_or("Unresolved source")?
            .clone();
        if self.world.rows.contains_key(&address.0)
            || provider.plan.relations[&address.0.relation].fields[&address.1].storage
                != StorageClass::CollaborativeText
            || !reader.plan.accepts_export(
                expected.ty.ty,
                &provider.plan,
                provider.plan.relations[&address.0.relation].fields[&address.1]
                    .ty
                    .ty,
            )
        {
            return Err("Incompatible text".into());
        }
        let mut value = checked(source.world.project_text(
            labels,
            self.session.clearance(),
            &provider.plan,
            address.clone(),
        ))?;
        let by = labels.observed(&target.label)?;
        value.label = labels.passed_on(&[&value.label], LedBy::Data(&by))?;
        if !commonfabric_core_exec::cfc::readable(&value, self.session.clearance(), labels)? {
            return Err("Text unavailable".into());
        }
        let mut history = source
            .world
            .text
            .get(&address)
            .ok_or("Missing history")?
            .clone();
        history.anchors.clear();
        let version = history.version();
        let link = Datum::new(
            Value::Reference(Reference::Field {
                row: address.0.clone(),
                field: address.1,
                writable: false,
            }),
            value.label.clone(),
        );
        let local = InputId(
            *reader
                .lock
                .exports
                .active
                .get(&format!("member:{}.{}.{name}", reader.name, input))
                .ok_or("Missing text input")?,
        );
        let optional = Datum::new(Value::Some(value.clone()), value.label.clone());
        self.arguments.insert(local, optional.clone());
        let slot = (source.instance, interface, Some(field));
        self.world.member_values.insert(slot, optional);
        self.world
            .member_unavailable
            .insert(slot, Datum::new(Value::Bool(false), target.label.clone()));
        self.world
            .member_text
            .insert((source.instance, interface, field), link);
        self.world.borrowed_text.insert(address, (value, history));
        Ok(version)
    }
}

#[test]
fn a_reader_learns_whether_a_value_failed_under_the_label_of_the_value() {
    use commonfabric_core_ir::plan::UnavailableReason;
    use commonfabric_core_kernel::Atom;
    let mut labels = LabelDictionary::new();
    let mut label = |name: &str| {
        let confidential = Label {
            confidentiality: vec![vec![Atom::User(name.into())]],
            integrity: vec![],
        };
        labels.intern(confidential).unwrap()
    };
    let (handle, secret) = (label("handle"), label("secret"));
    let failed = Datum::new(Value::Reason(UnavailableReason::Error), secret.clone());
    let read = Datum::new(Value::Bool(true), secret.clone());
    let both = labels.join_ids(&handle, &secret).unwrap();
    let cases = [
        (Some(&failed), true, &both),
        (Some(&read), false, &both),
        // A reader who may not read the value gets one answer for both.
        (None, true, &handle),
    ];
    for (value, expected, label) in cases {
        let status = unavailable(value, &handle, &mut labels).unwrap();
        assert_eq!(*status.value, Value::Bool(expected));
        assert_eq!(&status.label, label);
    }
}

#[test]
fn dropping_the_last_window_leaves_a_page_without_query_sources() {
    let mut world = World::default();
    let key = (Id::from_bytes([3; 32]), InterfaceId(1));
    let first = ExportFieldId(0);
    let second = ExportFieldId(1);
    let sources = world.member_queries.entry(key).or_default();
    let hidden = Datum::new(Value::Bool(true), LabelDictionary::default().public());
    for field in [first, second] {
        sources.insert(Member::Window(field), Err(hidden.clone()));
    }
    remove_windows(&mut world, key, [first]);
    let remaining = &world.member_queries[&key];
    assert!(!remaining.contains_key(&Member::Window(first)));
    assert!(remaining.contains_key(&Member::Window(second)));
    remove_windows(&mut world, key, [second]);
    assert!(world.member_queries.is_empty());
}

/// Two dictionaries can belong to one space. Changing dictionaries alone
/// preserves the identity of a line a reader lent to a card.
#[test]
fn a_line_keeps_its_name_only_in_its_own_space() {
    let source = LabelDictionary::new();
    let mut labels = LabelDictionary::new();
    let audience = labels.public();
    let instance = Id::from_bytes([2; 32]);
    let key = RowKey {
        relation: RelationId(1),
        id: Id::from_bytes([3; 32]),
    };
    for origin in [RowOrigin::Here, RowOrigin::Elsewhere(instance)] {
        let export = Projection {
            view: ViewId(1),
            datum: Datum::new(
                Value::Reference(Reference::Row(key.clone())),
                source.public(),
            ),
            rows: [(
                key.clone(),
                LiveRow {
                    existence: source.public(),
                    fields: Default::default(),
                },
            )]
            .into(),
            remaining: EXPORT_FUEL,
            provider: PlanHash([1; 32]),
            instance,
            occurrence: instance,
        };
        let Ok(sent) =
            transfer_export(Ok(export), origin, &source, &mut labels, &audience).unwrap()
        else {
            panic!("the line is public")
        };
        let Value::Reference(Reference::Row(given)) = &*sent.value.value else {
            panic!("the export names a line")
        };
        assert_eq!(given == &key, matches!(origin, RowOrigin::Here));
        assert!(sent.rows.contains_key(given));
    }
}
